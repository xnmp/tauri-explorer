//! Headless UI tests for Git status badges, the Git palette commands and the
//! Source Control panel, against REAL temp repositories driven with the git
//! CLI. Assertions read what the window painted (chip letters, panel rows,
//! the branch line) and what git reports afterwards (index, commits, files).

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::git::GitStatusCode;
use explorer_gpui::domain::theme::Rgba;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point,
    SharedString, TestAppContext, WindowBounds, WindowOptions,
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
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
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
        state.settings.new_tab_home = false;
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
    cx.dispatch_action(fx.handle, Run::keys(id));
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
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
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

/// Bounds of the elements with id `id` inside the element with id `scope`.
fn bounds_in(
    cx: &mut TestAppContext,
    fx: &Fixture,
    scope: &str,
    id: &str,
) -> Vec<Bounds<gpui_kit::Pixels>> {
    let scope = ElementId::from(SharedString::from(scope.to_string()));
    let id = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::snapshots(w)
            .into_iter()
            .filter(|e| e.visible() && e.path().contains(&scope) && e.path().last() == Some(&id))
            .map(|e| e.bounds())
            .collect()
    })
    .unwrap()
}

/// The opaque colour at (`x`, `y`) of a rasterised icon (BGRA).
fn pixel(image: &gpui_kit::RenderImage, x: f32, y: f32) -> Rgba {
    let w = image.size(0).width.0 as usize;
    let i = 4 * (y as usize * w + x as usize);
    let b = image.as_bytes(0).unwrap();
    Rgba(b[i + 2], b[i + 1], b[i], 255)
}

/// `git-repository-badge.spec.ts` and `git-repo-icon-theme.spec.ts`
/// (LB:git-repository-badge, LB:git-repo-icon-theme, R:comp-10,
/// R:comp-11): in Details, List and Tiles a repository folder (and only
/// it) draws the Git folder whose branch glyph is centred on the icon,
/// left of 80% of it and, in Tiles, clear of the peek caret; with Git
/// status off too. Under light, dark, aurora, hacker and horizon its body
/// is the theme's `--icon-git-badge` (never the ordinary folder colour;
/// horizon's lavender, not its red accent), each theme's differs from
/// dark's, and the glyph is knocked out in `--icon-git-badge-glyph`
/// (the window background).
#[gpui_kit::test]
fn repository_folders_draw_the_git_folder_and_glyph_in_every_view_and_theme(
    cx: &mut TestAppContext,
) {
    use explorer_gpui::domain::file_icons::RepositoryGlyph;
    use explorer_gpui::ui::icons::{rasterise, Artwork};
    use explorer_gpui::ui::theme::Tokens;

    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for d in ["my-project", "Documents"] {
        fs::create_dir(base.join(d)).unwrap();
    }
    git(&base.join("my-project"), &["init", "-q"]);
    let repo = format!("entry-{}", s(&base.join("my-project")));
    let plain = format!("entry-{}", s(&base.join("Documents")));
    let caret = format!("caret-{}", s(&base.join("my-project")));
    let fx = open(cx, dir, base, false);

    let mut badges: Vec<(&str, Rgba)> = Vec::new();
    for theme in ["light", "dark", "aurora", "hacker", "horizon"] {
        // The filled (Material) folder: hacker suggests Minimal's outline
        // one, which `ui_icon_packs` covers.
        cx.update(|cx| {
            AppState::update_settings(cx, |s| {
                s.theme = theme.into();
                s.icon_theme = "material".into();
            })
        });
        settle(cx, &fx);
        let tk = cx.read(Tokens::get);
        for (view, large) in [
            (CommandId::ViewDetails, false),
            (CommandId::ViewList, false),
            (CommandId::ViewTiles, true),
        ] {
            run(cx, &fx, view);
            let at = format!("{theme} {view:?}");
            let icons = bounds_in(cx, &fx, &repo, "git-repo-folder");
            assert_eq!(icons.len(), 1, "{at}");
            assert!(
                bounds_in(cx, &fx, &plain, "git-repo-folder").is_empty(),
                "{at}"
            );
            let icon = icons[0];

            // The glyph's node discs, mapped from the viewBox to the window.
            let side = if large { 48.0 } else { 18.0 };
            let k = f32::from(icon.size.width) / side;
            let nodes = RepositoryGlyph::of(large).nodes();
            let x0 = f32::from(icon.origin.x);
            let y0 = f32::from(icon.origin.y);
            let left = x0 + k * nodes.iter().map(|n| n.0 - n.2).fold(f32::MAX, f32::min);
            let right = x0 + k * nodes.iter().map(|n| n.0 + n.2).fold(f32::MIN, f32::max);
            let top = y0 + k * nodes.iter().map(|n| n.1 - n.2).fold(f32::MAX, f32::min);
            let bottom = y0 + k * nodes.iter().map(|n| n.1 + n.2).fold(f32::MIN, f32::max);
            let width = f32::from(icon.size.width);
            assert!(
                ((left + right) / 2.0 - (x0 + width / 2.0)).abs() < width * 0.06,
                "{at}"
            );
            assert!(right < x0 + width * 0.8, "{at}");
            if large {
                let carets = bounds_in(cx, &fx, &repo, &caret);
                assert_eq!(carets.len(), 1, "{at}: the peek caret is drawn");
                let c = carets[0];
                assert!(
                    right <= f32::from(c.origin.x) || bottom <= f32::from(c.origin.y),
                    "{at}: glyph {left}..{right} x {top}..{bottom} vs caret {c:?}"
                );
            }

            // What the repository and an ordinary folder paint in this
            // theme, at twice the drawn size.
            let device = (2.0 * width).round() as u32;
            let paint = |repository: bool, cx: &mut TestAppContext| {
                let art =
                    cx.read(|cx| Artwork::for_entry(&tk, "f", true, repository, false, side, cx));
                cx.update(|cx| rasterise(&art, device, cx)).unwrap()
            };
            let (repo_img, plain_img) = (paint(true, cx), paint(false, cx));
            let px = |vx: f32| vx * device as f32 / side;
            // Front body left of the glyph, and the trunk's lower node.
            let body = if large { (10.0, 30.0) } else { (4.0, 11.0) };
            let node = nodes[1];
            let repo_body = pixel(&repo_img, px(body.0), px(body.1));
            // The front panel is the Git colour lit from above: one shade on
            // a small folder, a run down to the colour itself on a large one.
            let git = tk.t.git_badge;
            if large {
                let lit = git.shade(0.07, 1.0);
                for (got, a, b) in [
                    (repo_body.0, git.0, lit.0),
                    (repo_body.1, git.1, lit.1),
                    (repo_body.2, git.2, lit.2),
                ] {
                    assert!(
                        (a.min(b).saturating_sub(1)..=a.max(b).saturating_add(1)).contains(&got),
                        "{at}: {repo_body:?} is the Git colour {git:?} up to {lit:?}"
                    );
                }
            } else {
                assert_eq!(repo_body, git.shade(0.035, 1.0), "{at}: the Git colour");
            }
            assert_ne!(repo_body, pixel(&plain_img, px(body.0), px(body.1)), "{at}");
            assert_eq!(
                pixel(&repo_img, px(node.0), px(node.1)),
                tk.t.git_badge_glyph,
                "{at}: the glyph is knocked out"
            );
            assert_eq!(tk.t.git_badge_glyph, tk.t.background, "{at}");
        }
        badges.push((theme, tk.t.git_badge));
    }
    let dark = badges[1].1;
    assert_ne!(badges[0].1, dark, "light");
    for (theme, badge) in &badges[2..] {
        assert_ne!(*badge, dark, "{theme}");
    }
    assert_eq!(badges[4].1, Rgba::hex(0xb877db), "horizon's lavender");
    assert_ne!(badges[4].1, Rgba::hex(0xe95678), "not horizon's red");
}

/// `FileItem.svelte` `.name-text { flex: 1 }` + `.git-indicator { margin-right:
/// 8px }` (Details: the chip ends the name cell), `ListView.svelte`'s
/// `.list-item > [data-drag-name] { flex: 1 }` (List: the chip ends the
/// item, inside its 8px padding; git-status-list draws docs' U at x~774,
/// not after the name: PIX-2(k)) and `TileSurface.svelte` (Tiles: absolute,
/// top 4px / right 6px inside the 1px border). The parity harness found
/// Details and Tiles drawing the chip straight after the name / 2px too far
/// right (PX-H1).
#[gpui_kit::test]
fn the_git_chip_sits_where_each_view_puts_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let path = s(&fx.root.join("tracked.txt"));
    let name_right = |cx: &mut TestAppContext, fx: &Fixture| {
        cx.update_window(fx.handle, |_, w, _| {
            let id = ElementId::from(SharedString::from(format!("entry-{path}")));
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.visible() && t.path().contains(&id) && t.text() == "tracked.txt")
                .map(|t| t.bounds())
                .next()
        })
        .unwrap()
    };
    let entry = format!("entry-{path}");
    let chip_id = format!("git-{path}");
    for view in [CommandId::ViewDetails, CommandId::ViewList] {
        run(cx, &fx, view);
        let chip = bounds_in(cx, &fx, &entry, &chip_id)[0];
        let row = cx
            .update_window(fx.handle, |_, w, _| {
                w.try_find(entry.clone()).map(|e| e.bounds())
            })
            .unwrap();
        let text = name_right(cx, &fx).expect("name drawn");
        let gap = chip.left() - text.right();
        if view == CommandId::ViewList {
            let row = row.expect("row");
            let inside = row.right() - chip.right();
            assert!(
                text.size.width > gpui_kit::px(150.)
                    && inside >= gpui_kit::px(8.)
                    && inside <= gpui_kit::px(10.),
                "List: the name takes the spare width and the chip ends the item, 8px in: \
                 {text:?} gap {gap:?}, {chip:?} in {row:?}"
            );
        } else {
            // The name takes the spare width: the chip is far from a short
            // name, and its right edge keeps 8px from the cell's end, which
            // is where the next column's text starts less its 10px gap.
            assert!(
                text.size.width > gpui_kit::px(120.),
                "Details: the name takes the cell's spare width: {text:?}"
            );
            let row = row.expect("row");
            assert!(
                chip.right() + gpui_kit::px(8.) <= row.right(),
                "Details: the chip ends the name cell, 8px short of the next column: {chip:?} in {row:?}"
            );
        }
    }
    run(cx, &fx, CommandId::ViewTiles);
    let chip = bounds_in(cx, &fx, &entry, &chip_id)[0];
    let tile = cx
        .update_window(fx.handle, |_, w, _| {
            w.try_find(entry.clone()).map(|e| e.bounds())
        })
        .unwrap()
        .expect("tile");
    assert!(
        (tile.right() - chip.right() - gpui_kit::px(7.)).abs() < gpui_kit::px(0.6)
            && (chip.top() - tile.top() - gpui_kit::px(5.)).abs() < gpui_kit::px(0.6),
        "Tiles: top 4px, right 6px inside the 1px border: {chip:?} in {tile:?}"
    );
}

/// `5c05c699d` (#1852; it supersedes A:114's letter-only badge): a status
/// indicator is a 16px chip, at least 16px wide, filled with its status
/// colour at 14% over the row (a modified file's differs from an
/// untracked one's), in every view.
#[gpui_kit::test]
fn the_git_chip_is_a_faint_16px_fill_in_its_status_colour(cx: &mut TestAppContext) {
    use explorer_gpui::domain::git::Tone;
    use explorer_gpui::ui::theme::{hsla, Tokens};
    let fx = fixture(cx);
    let tk = cx.read(Tokens::get);
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        for (name, tone) in [
            ("tracked.txt", Tone::Modified),
            ("new.txt", Tone::Untracked),
        ] {
            let path = s(&fx.root.join(name));
            let chip = bounds_in(cx, &fx, &format!("entry-{path}"), &format!("git-{path}"))[0];
            assert_eq!(chip.size.height, gpui_kit::px(16.), "{view:?} {name}");
            assert!(chip.size.width >= gpui_kit::px(16.), "{view:?} {name}");
            let want = hsla(tk.t.git_color(tone).mix_transparent(14.0));
            let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
            let fill = quads.iter().find(|q| {
                let b = common::paint::f32_bounds(chip);
                (q.bounds.origin.x.0 / scale - b.origin.x).abs() < 0.6
                    && (q.bounds.origin.y.0 / scale - b.origin.y).abs() < 0.6
                    && (q.bounds.size.width.0 / scale - b.size.width).abs() < 0.6
                    && (q.bounds.size.height.0 / scale - b.size.height).abs() < 0.6
            });
            let fill = fill.unwrap_or_else(|| panic!("{view:?} {name}: the chip paints a fill"));
            assert!(
                fill.background
                    .as_solid()
                    .is_some_and(|c| common::paint::same(c, want)),
                "{view:?} {name}: {tone:?} at 14%: {:?}",
                fill.background
            );
        }
    }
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

/// `git-status-chips.spec.ts` (LB:git-status-chips): a modified name takes
/// `--git-modified`, an untracked one `--git-untracked` (each its theme's
/// own readable shade, never the text colour), a clean name keeps
/// `--text-primary`, in light and dark; with Git status off every name is
/// the text colour again.
#[gpui_kit::test]
fn names_take_their_git_tone_and_clean_names_the_text_colour(cx: &mut TestAppContext) {
    use explorer_gpui::ui::theme::Tokens;
    let fx = fixture(cx);
    let tint = |cx: &mut TestAppContext, name: &str| {
        let path = s(&fx.root.join(name));
        fx.ws
            .read_with(cx, |ws, cx| ws.active_pane().read(cx).name_tint(&path, cx))
            .unwrap()
    };
    for (theme, modified, untracked) in [
        ("light", Rgba(152, 84, 5, 255), Rgba(19, 119, 58, 255)),
        ("dark", Rgba(229, 181, 74, 255), Rgba(74, 222, 128, 255)),
    ] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.theme = theme.into()));
        settle(cx, &fx);
        let t = cx.read(Tokens::get).t;
        assert_eq!(tint(cx, "tracked.txt"), modified, "{theme}");
        assert_eq!(tint(cx, "new.txt"), untracked, "{theme}");
        assert_eq!(tint(cx, "clean.txt"), t.text_primary, "{theme}");
        assert_ne!(modified, t.text_primary, "{theme}");
        assert_ne!(untracked, t.text_primary, "{theme}");
    }
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_git_status = false));
    settle(cx, &fx);
    let text = cx.read(Tokens::get).t.text_primary;
    for name in ["tracked.txt", "new.txt", "clean.txt"] {
        assert_eq!(tint(cx, name), text, "{name} with Git status off");
    }
}

/// The parity report: a repository peeked from a folder outside it showed
/// no chips or tints on its entries. `useEntryGitStatus` keys a peek row by
/// its parent folder, whose own repository answers, so the peeked entries
/// get their statuses in Details and List, and an edit in the repo reaches
/// them when the peek folder is rescanned. A Tiles panel's tile is keyed by
/// the panel's folder too, so it wears the same chip and tint (dev #2147
/// fixed the WebView's `panelTile`, which keyed it by the pane's folder;
/// PIX-2(k)).
#[gpui_kit::test]
fn a_repository_peeked_from_outside_shows_its_entries_statuses(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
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
        let entry = ElementId::from(SharedString::from(format!(
            "entry-{}",
            s(&demo.join("tracked.txt"))
        )));
        let ink = cx
            .update_window(fx.handle, |_, w, _| {
                gpui_kit::base::test_support::texts(w)
                    .into_iter()
                    .find(|t| t.visible() && t.path().contains(&entry))
                    .map(|t| t.color())
            })
            .unwrap()
            .expect("the peeked name drawn");
        let t = cx.read(explorer_gpui::ui::theme::Tokens::get).t;
        let primary = explorer_gpui::ui::theme::hsla(t.text_primary);
        assert_ne!(ink, primary, "{view:?}: the peeked name is tinted");
    }
    run(cx, &fx, CommandId::ViewDetails);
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
    let plain_root = explorer_gpui::domain::wire::canonicalize(plain.path()).unwrap();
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
    keys(cx, fx, "ctrl-shift-g");
    assert!(exists(cx, fx, "scm-panel"), "Ctrl+Shift+G opens the panel");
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
    keys(cx, &fx, "ctrl-shift-g");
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
    let plain_root = explorer_gpui::domain::wire::canonicalize(plain.path()).unwrap();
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
    let plain_root = explorer_gpui::domain::wire::canonicalize(plain.path()).unwrap();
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

/// Where the window's keyboard focus is, as a comparable handle.
fn focused(cx: &mut TestAppContext, fx: &Fixture) -> Option<gpui_kit::FocusHandle> {
    cx.update_window(fx.handle, |_, w, cx| w.focused(cx))
        .unwrap()
}

/// Whether the keyboard is inside any pane's SCM panel.
fn in_scm(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    let ws = fx.ws.clone();
    cx.update_window(fx.handle, move |_, w, cx| {
        let ws = ws.read(cx);
        ws.workspace().active_tab().panes().iter().any(|id| {
            ws.pane(*id)
                .and_then(|p| p.read(cx).scm_panel(cx))
                .is_some_and(|scm| {
                    use gpui_kit::Focusable as _;
                    scm.read(cx).focus_handle(cx).contains_focused(w, cx)
                })
        })
    })
    .unwrap()
}

fn on_list(
    cx: &mut TestAppContext,
    fx: &Fixture,
    pane: &Entity<explorer_gpui::ui::pane::PaneView>,
) -> bool {
    let pane = pane.clone();
    cx.update_window(fx.handle, move |_, w, cx| {
        pane.read(cx).focus_handle_ref().is_focused(w)
    })
    .unwrap()
}

/// The page's commit box and filter never keep Tab (a `<textarea>` and an
/// `<input>` let it move focus on): with the SCM panel open, Tab and
/// Shift+Tab walk the whole window's order, every press moving the
/// keyboard, and come back round to the list. From either split pane.
#[gpui_kit::test]
fn tab_walks_through_the_scm_panel_and_back_to_the_list(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    let fx = open_with(cx, dir, root, |s| {
        s.show_git_status = true;
        s.show_scm_panel = true;
    });
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    assert!(exists(cx, &fx, "scm-panel"));
    for split in [false, true] {
        if split {
            keys(cx, &fx, "ctrl-shift-d");
        }
        let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
        assert!(
            on_list(cx, &fx, &pane),
            "split {split}: the list has the keys"
        );
        for key in ["tab", "shift-tab"] {
            let mut seen_scm = false;
            let mut back = false;
            for step in 0..150 {
                let before = focused(cx, &fx);
                keys(cx, &fx, key);
                let now = focused(cx, &fx);
                assert_ne!(
                    now, before,
                    "split {split} {key} {step}: the keyboard moved on"
                );
                let in_scm = in_scm(cx, &fx);
                seen_scm |= in_scm;
                if on_list(cx, &fx, &pane) {
                    back = true;
                    break;
                }
            }
            assert!(back, "split {split} {key}: back round to the list");
            assert!(seen_scm, "split {split} {key}: through the SCM panel");
        }
    }
}

/// Focus arriving in a pane's SCM panel makes that pane the active one
/// (`ExplorerPane.svelte`'s `<section onfocusincapture>` holds the panel).
#[gpui_kit::test]
fn focus_in_a_panes_scm_panel_activates_the_pane(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    let fx = open_with(cx, dir, root, |s| {
        s.show_git_status = true;
        s.show_scm_panel = true;
    });
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    keys(cx, &fx, "ctrl-shift-d");
    let panes: Vec<_> = fx.ws.read_with(cx, |ws, _| {
        ws.workspace()
            .active_tab()
            .panes()
            .iter()
            .map(|id| ws.pane(*id).unwrap().clone())
            .collect()
    });
    let (left, right) = (panes[0].clone(), panes[1].clone());
    let active = |cx: &mut TestAppContext| {
        fx.ws
            .read_with(cx, |ws, _| ws.active_pane())
            .read_with(cx, |p, _| p.id)
    };
    assert_eq!(active(cx), right.read_with(cx, |p, _| p.id));
    let filter = left
        .read_with(cx, |p, cx| p.scm_panel(cx))
        .expect("the left pane's panel")
        .read_with(cx, |scm, _| scm.filter_input().clone());
    cx.update_window(fx.handle, |_, w, cx| {
        filter.update(cx, |f, cx| f.focus(w, cx))
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(
        active(cx),
        left.read_with(cx, |p, _| p.id),
        "the pane whose panel took the keyboard is active"
    );
}

/// Review round 5: a text field in the pane keeps its editing keys. The
/// pane's commands bind in the pane's context with `!Input` for keys a
/// field types (Delete, Backspace) and lose to the field's own deeper
/// bindings for the rest (Ctrl+A), as `window-keys.ts` passes them to an
/// `<input>` or `<textarea>`: in the SCM commit box and the SCM filter
/// they edit the text, and the folder, the list's selection and the
/// rename state stay as they were.
#[gpui_kit::test]
fn the_scm_fields_keep_delete_backspace_and_select_all(cx: &mut TestAppContext) {
    for field in ["commit box", "filter"] {
        let fx = fixture(cx);
        open_scm(cx, &fx);
        click(
            cx,
            &fx,
            format!("entry-{}", s(&fx.root.join("tracked.txt"))),
        );
        let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
        let state = |cx: &mut TestAppContext| {
            pane.read_with(cx, |p, _| {
                (p.state.selected_entries().len(), p.state.edit.is_some())
            })
        };
        assert_eq!(state(cx), (1, false), "{field}: one row selected");
        let panel = pane.read_with(cx, |p, cx| p.scm_panel(cx)).expect("panel");
        let value: Box<dyn Fn(&mut TestAppContext) -> String> = if field == "filter" {
            let input = panel.read_with(cx, |scm, _| scm.filter_input().clone());
            cx.update_window(fx.handle, {
                let input = input.clone();
                move |_, w, cx| input.update(cx, |f, cx| f.focus(w, cx))
            })
            .unwrap();
            settle(cx, &fx);
            Box::new(move |cx| input.read_with(cx, |f, _| f.value().to_string()))
        } else {
            let id = message_input_id(cx, &fx);
            click(cx, &fx, id);
            let input = panel.read_with(cx, |scm, _| scm.message_input().clone());
            Box::new(move |cx| input.read_with(cx, |f, _| f.value().to_string()))
        };
        let typed = |cx: &mut TestAppContext, text: &str| {
            cx.update_window(fx.handle, |_, w, cx| w.input(text, cx))
                .unwrap();
            settle(cx, &fx);
        };
        typed(cx, "abcd");
        keys(cx, &fx, "backspace");
        assert_eq!(value(cx), "abc", "{field}: Backspace edits");
        keys(cx, &fx, "left delete");
        assert_eq!(value(cx), "ab", "{field}: Delete edits");
        keys(cx, &fx, &common::field_chord("ctrl-a"));
        typed(cx, "x");
        assert_eq!(value(cx), "x", "{field}: Ctrl+A selected the text");
        // Keys a field does not bind fall to nothing, not to the pane's
        // Rename and Delete Permanently.
        keys(cx, &fx, "f2 shift-delete");
        assert_eq!(state(cx), (1, false), "{field}: the list is untouched");
        assert!(
            fx.root.join("tracked.txt").exists(),
            "{field}: nothing deleted"
        );
        let dialog = cx
            .update_window(fx.handle, |_, w, cx| {
                explorer_gpui::ui::modal::is_open(w, cx)
            })
            .unwrap();
        assert!(!dialog, "{field}: no delete prompt");
    }
}

/// The repository's watch registers on the blocking pool, never the UI
/// thread (PV-a2-W1): while it hangs the badges still load, a registration
/// whose indicators were turned off meanwhile is dropped when it lands,
/// and turning them on again watches the repository.
#[gpui_kit::test]
fn a_hung_repository_watch_registration_leaves_the_window_working(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    let fx = open(cx, dir, root.clone(), false);
    let sub = root.join("sub");
    navigate(cx, &fx, &sub);
    fx.watcher.stall(&root);
    run(cx, &fx, CommandId::ToggleGitStatus);
    assert_eq!(chip(cx, &fx, &sub, "inner.txt").as_deref(), Some("M"));
    assert_eq!(fx.watcher.changed(&root), 0, "not registered yet");
    run(cx, &fx, CommandId::ToggleGitStatus);
    fx.watcher.release(&root);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(
        fx.watcher.live(&root),
        0,
        "the late registration is dropped"
    );
    run(cx, &fx, CommandId::ToggleGitStatus);
    assert_eq!(fx.watcher.changed(&root), 1, "on again, it is watched");
}

/// The pane's repository watch, refused by the platform, is asked for again
/// at the next refresh instead of leaving the badges deaf (PV-a2-W1).
#[gpui_kit::test]
fn a_refused_repository_watch_is_tried_again(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    let fx = open(cx, dir, root.clone(), false);
    // The pane's own folder watch on the root, made before the refusal.
    let folder = fx.watcher.live(&root);
    fx.watcher.refuse(&root, true);
    run(cx, &fx, CommandId::ToggleGitStatus);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(fx.watcher.live(&root), folder, "refused");
    fx.watcher.refuse(&root, false);
    run(cx, &fx, CommandId::Refresh);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(
        fx.watcher.live(&root),
        folder + 1,
        "the refresh registered it"
    );
}

/// A peeked repository's watch, refused, is asked for again when the peek
/// statuses next load (PV-a2-W1).
#[gpui_kit::test]
fn a_refused_peeked_repository_watch_is_tried_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let demo = base.join("demo");
    fs::create_dir(&demo).unwrap();
    git(&demo, &["init", "-q", "-b", "main"]);
    fs::write(demo.join("tracked.txt"), "v1\n").unwrap();
    git(&demo, &["add", "-A"]);
    git(&demo, &["commit", "-q", "-m", "init"]);
    let fx = open(cx, dir, base.clone(), true);
    fx.watcher.refuse(&demo, true);
    click(cx, &fx, format!("caret-{}", s(&demo)));
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(fx.watcher.live(&demo), 0);
    fx.watcher.refuse(&demo, false);
    run(cx, &fx, CommandId::Refresh);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(
        fx.watcher.live(&demo),
        2,
        "the peek folder and its repository, asked for again"
    );
}

/// [`open_with`] over a `settings.json` holding `blob`, read as the app
/// reads it at launch (its migrations included). Returns the config dir.
fn open_with_settings_file(
    cx: &mut TestAppContext,
    dir: TempDir,
    root: PathBuf,
    blob: serde_json::Value,
) -> (Fixture, TempDir) {
    let config = tempfile::tempdir().unwrap();
    fs::write(config.path().join("settings.json"), blob.to_string()).unwrap();
    let store = config.path().join("gpui-state.json");
    let start = s(&root.join("sub"));
    let watcher = ManualWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(store));
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = s(&root);
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1400.), px(900.)),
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
        watcher,
    };
    settle(cx, &fx);
    (fx, config)
}

/// `tab-title-git-root-legacy-settings.spec.ts` (#506, scar C:c2802e606):
/// a `settings.json` from before #471 still pins `tabTitleGitRoot: false`
/// with no version stamp; it reads as the new default, so the tab shows the
/// branch icon and repo › folder, and the blob's other settings survive.
/// A stamped `false` is the user's own choice and is honoured.
#[gpui_kit::test]
fn a_legacy_settings_file_still_shows_the_git_tab_icon(cx: &mut TestAppContext) {
    if cfg!(target_os = "macos") {
        return; // a lone tab is in the native title bar there
    }
    let (dir, root) = repo();
    let repo_name = explorer_gpui::domain::paths::basename(&s(&root)).to_string();
    let legacy = serde_json::json!({
        "showWindowControls": true,
        "tabTitleGitRoot": false,
        "previewFontSize": 20,
        "autoEnterSingleSubdir": true,
    });
    let (fx, _config) = open_with_settings_file(cx, dir, root, legacy);
    assert!(exists(cx, &fx, "tab-icon-git"), "the git icon");
    assert_eq!(
        texts_in(cx, &fx, "tab-strip"),
        [repo_name, "sub".to_string()]
    );
    let kept = cx.read(|cx| {
        let s = &AppState::get(cx).settings;
        (s.preview_font_size, s.auto_enter_single_subdir)
    });
    assert_eq!(kept, (20., true), "the blob's other settings survive");

    let (dir, root) = repo();
    let stamped = serde_json::json!({
        "showWindowControls": true,
        "tabTitleGitRoot": false,
        "settingsVersion": 1,
    });
    let (fx, _config) = open_with_settings_file(cx, dir, root, stamped);
    assert!(!exists(cx, &fx, "tab-icon-git"), "the user's own opt-out");
    assert_eq!(texts_in(cx, &fx, "tab-strip"), ["sub"]);
}

// ── Fix-history rules (batch SCAR2) ────────────────────────────────────────

/// The prompt the empty message box shows (its placeholder).
fn message_prompt(cx: &mut TestAppContext, fx: &Fixture) -> String {
    fx.ws.read_with(cx, |ws, cx| {
        let panel = ws.active_pane().read(cx).scm_panel(cx).expect("panel");
        let panel = panel.read(cx);
        let input = panel.message_input().read(cx);
        input.presentation().placeholder().to_string()
    })
}

fn commit_count(root: &Path) -> String {
    git(root, &["rev-list", "--count", "HEAD"])
}

/// A:038: the empty message box says how to amend, where the user is
/// about to act; Ctrl+Enter with no message then amends the previous
/// commit with what is staged, and the Amend toggle changes the prompt.
#[gpui_kit::test]
fn the_message_prompt_offers_amend_and_ctrl_enter_amends(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_scm(cx, &fx);
    assert_eq!(
        message_prompt(cx, &fx),
        "Message (Enter to commit, Ctrl+Enter to amend)"
    );
    click(cx, &fx, "scm-stage-changes-tracked.txt");
    let id = message_input_id(cx, &fx);
    click(cx, &fx, id);
    // Ctrl+Enter on every platform, Cmd+Enter on a Mac too (the WebView
    // takes `ctrlKey || metaKey`).
    press(cx, &fx, "ctrl-enter");
    assert_eq!(commit_count(&fx.root), "1\n", "no new commit");
    assert_eq!(git(&fx.root, &["log", "-1", "--format=%s"]), "init\n");
    assert_eq!(git(&fx.root, &["show", "HEAD:tracked.txt"]), "v2 edited\n");
    click(cx, &fx, "scm-amend");
    assert_eq!(message_prompt(cx, &fx), "Amend commit message (optional)");
}

/// `97e3383cc`: one commit at a time: Enter pressed again while a commit
/// is still running makes no second commit and reports no failure.
#[gpui_kit::test]
fn a_second_enter_while_committing_makes_no_second_commit(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_scm(cx, &fx);
    click(cx, &fx, "scm-stage-changes-tracked.txt");
    type_message(cx, &fx, "once");
    // Both presses land before the first commit runs.
    cx.simulate_keystrokes(fx.handle, "enter enter");
    settle(cx, &fx);
    assert_eq!(commit_count(&fx.root), "2\n", "exactly one new commit");
    assert_eq!(git(&fx.root, &["log", "-1", "--format=%s"]), "once\n");
    assert_eq!(
        texts_in(cx, &fx, "scm-commit-error"),
        Vec::<String>::new(),
        "and no failure shown"
    );
}

/// A commit outlives the panel it was sent from: closing the panel right
/// after Enter neither drops the commit nor leaves it half done.
#[gpui_kit::test]
fn a_commit_finishes_after_its_panel_closes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_scm(cx, &fx);
    click(cx, &fx, "scm-stage-changes-tracked.txt");
    type_message(cx, &fx, "kept");
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane().clone());
    let panel = pane.read_with(cx, |p, cx| p.scm_panel(cx)).unwrap();
    // One update, so the commit cannot start before the panel goes.
    cx.update_window(fx.handle, |_, window, cx| {
        panel.update(cx, |p, cx| p.commit(false, cx));
        drop(panel);
        pane.update(cx, |p, cx| p.toggle_scm(window, cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert!(!exists(cx, &fx, "scm-panel"));
    assert_eq!(git(&fx.root, &["log", "-1", "--format=%s"]), "kept\n");
}

/// `a51964d28`: Enter in the commit message commits and nothing else: the
/// file list's selection is not opened (the panel sits outside the list's
/// keys).
#[gpui_kit::test]
fn enter_in_the_message_box_never_opens_the_lists_selection(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_scm(cx, &fx);
    click(cx, &fx, format!("entry-{}", s(&fx.root.join("sub"))));
    let selected = fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .state
            .selection
            .cursor()
            .map(str::to_string)
    });
    assert_eq!(
        selected,
        Some(s(&fx.root.join("sub"))),
        "the folder is selected"
    );
    click(cx, &fx, "scm-stage-changes-tracked.txt");
    type_message(cx, &fx, "only commit");
    press(cx, &fx, "enter");
    assert_eq!(
        git(&fx.root, &["log", "-1", "--format=%s"]),
        "only commit\n"
    );
    let path = fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    });
    assert_eq!(path, s(&fx.root), "the selected folder was not opened");
}

// ── The SCM panel's width (`panel-resize-contract.spec.ts`) ────────────────

fn bounds_of(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Bounds<Pixels> {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
        .expect("drawn")
}

fn active_pane_id(cx: &mut TestAppContext, fx: &Fixture) -> u64 {
    fx.ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).id)
}

fn scm_width_setting(cx: &mut TestAppContext) -> f32 {
    cx.read(|cx| AppState::get(cx).settings.scm_panel_width)
}

/// `ResizeHandle` on the SCM panel (`ScmPanel.svelte`): the right edge
/// drags in design pixels within 200..500 and the width is saved on
/// release; the separator is a Tab stop that steps by 10 and jumps to the
/// bounds with Home and End.
#[gpui_kit::test]
fn the_scm_panel_edge_resizes_within_bounds_and_saves_the_width(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_scm(cx, &fx);
    let pane = active_pane_id(cx, &fx);
    let handle = format!("scm-resize-{pane}");
    assert_eq!(bounds_of(cx, &fx, "scm-panel").size.width, px(280.));
    let drag_by = |cx: &mut TestAppContext, dx: f32| {
        let at = bounds_of(cx, &fx, SharedString::from(handle.clone())).center();
        cx.update_window(fx.handle, |_, w, cx| {
            w.drag(at, point(at.x + px(dx), at.y), cx)
        })
        .unwrap();
        settle(cx, &fx);
        bounds_of(cx, &fx, "scm-panel").size.width
    };
    let moved = drag_by(cx, 100.);
    assert!(
        (f32::from(moved) - 380.0).abs() < 4.0,
        "follows the pointer: {moved:?} handle {:?} panel {:?}",
        bounds_of(cx, &fx, SharedString::from(handle.clone())),
        bounds_of(cx, &fx, "scm-panel")
    );
    assert!(
        (scm_width_setting(cx) - 380.0).abs() < 4.0,
        "saved on release"
    );
    assert_eq!(drag_by(cx, -900.), px(200.), "held at the minimum");
    assert_eq!(scm_width_setting(cx), 200.0);
    assert_eq!(drag_by(cx, 900.), px(500.), "capped at the maximum");
    assert_eq!(scm_width_setting(cx), 500.0);
    // From the keyboard: the stop takes focus, the file selection stays.
    let focus = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).scm_resize_focus());
    cx.update_window(fx.handle, |_, w, cx| focus.focus(w, cx))
        .unwrap();
    settle(cx, &fx);
    press(cx, &fx, "home");
    assert_eq!(scm_width_setting(cx), 200.0);
    press(cx, &fx, "right");
    assert_eq!(scm_width_setting(cx), 210.0);
    assert_eq!(bounds_of(cx, &fx, "scm-panel").size.width, px(210.));
    press(cx, &fx, "end");
    assert_eq!(scm_width_setting(cx), 500.0);
}

/// `inline-panels.ts`: in a narrow pane the list keeps min(96px, half)
/// while Miller columns and the SCM panel squeeze below their own
/// minimums, in proportion to them; nothing overflows the pane. A wide
/// pane leaves both at their preference.
#[gpui_kit::test]
fn a_narrow_panes_list_keeps_its_reserve_while_the_panels_squeeze(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_scm(cx, &fx);
    run(cx, &fx, CommandId::MillerLayers1);
    let pane = active_pane_id(cx, &fx);
    let width = |cx: &mut TestAppContext, id: SharedString| bounds_of(cx, &fx, id).size.width;
    let (miller, list) = (
        SharedString::from(format!("miller-{pane}")),
        SharedString::from(format!("pane-{pane}")),
    );
    assert_eq!(width(cx, miller.clone()), px(200.), "preferences when wide");
    assert_eq!(width(cx, "scm-panel".into()), px(280.));
    let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(gpui_kit::size(px(560.), px(900.)));
    settle(cx, &fx);
    let (m, s, l) = (
        f32::from(width(cx, miller.clone())),
        f32::from(width(cx, "scm-panel".into())),
        f32::from(width(cx, list.clone())),
    );
    assert!(
        (95.0..=97.0).contains(&l),
        "the list holds its 96px reserve: {l}"
    );
    assert!(m < 120.0 && s < 200.0, "below their minimums: {m} {s}");
    assert!(
        (m / s - 120.0 / 200.0).abs() < 0.02,
        "in proportion to them: {m} {s}"
    );
    let pane_box = bounds_of(cx, &fx, SharedString::from(format!("pane-frame-{pane}")));
    assert!(
        (m + s + l - f32::from(pane_box.size.width)).abs() < 3.0,
        "the row fills the pane without overflow: {m}+{s}+{l} in {pane_box:?}"
    );
}
