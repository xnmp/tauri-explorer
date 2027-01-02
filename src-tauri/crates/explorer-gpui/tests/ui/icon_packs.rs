//! Icon packs (`RM-24`): `e2e/default-file-icons.spec.ts`,
//! `special-folder-icons.spec.ts`, `special-folder-badges.spec.ts`,
//! `special-folder-icons-everywhere.spec.ts` and the Classic, Minimal and
//! Catppuccin halves of `html-document-icons.spec.ts`. The Material,
//! Classic, Minimal and Catppuccin packs, Follow Color Theme
//! (`--theme-icon-pack`) and Switch Icon Theme... with its preview and
//! revert. Assertions read the pack each surface draws (its
//! `data-icon-theme` mark), the pixels its artwork rasterises to, and the
//! saved `settings.json`.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use common::layout;
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::file_icons::IconPack;
use explorer_gpui::domain::theme::Rgba;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::icons::{rasterise, Artwork};
use explorer_gpui::ui::pane::PaneView;
use explorer_gpui::ui::theme::Tokens;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Pixels, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    config: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

const FILES: [&str; 6] = [
    "app.ts",
    "main.py",
    "notes.txt",
    "index.html",
    "photo.png",
    "blob.bin",
];
const FOLDERS: [&str; 2] = ["src", "plain"];

/// `user_themes`: `(file name, css)` in `<config>/themes/`.
fn fixture_with(cx: &mut TestAppContext, user_themes: &[(&str, &str)]) -> Fixture {
    fixture_in(cx, user_themes, |_| {})
}

/// [`fixture_with`], with `setup` adding to the files folder before the
/// window opens.
fn fixture_in(
    cx: &mut TestAppContext,
    user_themes: &[(&str, &str)],
    setup: impl FnOnce(&Path),
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let root = base.join("files");
    let config = base.join("config");
    fs::create_dir_all(config.join("themes")).unwrap();
    for (name, css) in user_themes {
        fs::write(config.join("themes").join(name), css).unwrap();
    }
    fs::create_dir_all(&root).unwrap();
    for name in FILES {
        fs::write(root.join(name), "x").unwrap();
    }
    for name in FOLDERS {
        fs::create_dir(root.join(name)).unwrap();
    }
    setup(&root);
    let start = s(&root);
    cx.update(|cx| {
        let mut state = AppState::new(Some(config.join("gpui-state.json")));
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
    });
    let (handle, ws) = open_window(cx, &start);
    let fx = Fixture {
        _dir: dir,
        root,
        config,
        handle,
        ws,
    };
    settle(cx, &fx);
    fx
}

/// Opens a window on `start`, as the shell opens one.
fn open_window(cx: &mut TestAppContext, start: &str) -> (AnyWindowHandle, Entity<WorkspaceView>) {
    let start = start.to_string();
    cx.update(|cx| {
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1400.), px(800.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    })
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, &[])
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

/// The pack the fixture's window draws in.
fn pack(cx: &mut TestAppContext, fx: &Fixture) -> IconPack {
    cx.update_window(fx.handle, |_, w, cx| Tokens::in_window(w, cx).icon_pack)
        .unwrap()
}

fn set(cx: &mut TestAppContext, fx: &Fixture, theme: &str, icon_theme: &str) {
    cx.update(|cx| {
        AppState::update_settings(cx, |s| {
            s.theme = theme.into();
            s.icon_theme = icon_theme.into();
        })
    });
    settle(cx, fx);
}

fn saved_icon_theme(fx: &Fixture) -> Option<String> {
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(fx.config.join("settings.json")).ok()?).ok()?;
    json.get("iconTheme")?.as_str().map(str::to_string)
}

fn mark(pack: IconPack) -> String {
    format!("icon-{}", pack.id())
}

/// The bounds of every visible element `id` inside element `scope`, with
/// the scope's own bounds.
fn found_in(
    cx: &mut TestAppContext,
    fx: &Fixture,
    scope: &str,
    id: &str,
) -> Vec<(Bounds<Pixels>, Bounds<Pixels>)> {
    let scope = gpui_kit::ElementId::from(SharedString::from(scope.to_string()));
    let id = gpui_kit::ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, _| {
        let snaps = gpui_kit::base::test_support::snapshots(w);
        let outer = snaps
            .iter()
            .find(|e| e.visible() && e.path().last() == Some(&scope))
            .map(|e| e.bounds());
        snaps
            .iter()
            .filter(|e| e.visible() && e.path().contains(&scope) && e.path().last() == Some(&id))
            .filter_map(|e| Some((e.bounds(), outer?)))
            .collect()
    })
    .unwrap()
}

fn panes(cx: &mut TestAppContext, fx: &Fixture) -> Vec<Entity<PaneView>> {
    fx.ws.read_with(cx, |ws, _| {
        ws.workspace()
            .active_tab()
            .panes()
            .into_iter()
            .filter_map(|id| ws.pane(id).cloned())
            .collect()
    })
}

const PACKS: [IconPack; 5] = [
    IconPack::Material,
    IconPack::Classic,
    IconPack::Minimal,
    IconPack::Catppuccin,
    IconPack::Pixel,
];

/// `default-file-icons.spec`, `special-folder-icons.spec` and
/// `html-document-icons.spec` (every pack): with each pack chosen, every
/// file and folder in Details, List and Tiles draws that pack's icon, and
/// only it, inside its row at 16px or more; the html file is the
/// web-document glyph in every pack; the pane's rows, icons and labels
/// keep the layout invariants.
#[gpui_kit::test]
fn every_view_draws_the_chosen_pack(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for want in PACKS {
        set(cx, &fx, "light", want.id());
        assert_eq!(pack(cx, &fx), want);
        for view in [
            CommandId::ViewDetails,
            CommandId::ViewList,
            CommandId::ViewTiles,
        ] {
            run(cx, &fx, view);
            let at = format!("{want:?} {view:?}");
            for name in FILES.iter().chain(FOLDERS.iter()) {
                let row = format!("entry-{}", s(&fx.root.join(name)));
                let icons = found_in(cx, &fx, &row, &mark(want));
                assert_eq!(icons.len(), 1, "{at} {name}");
                let (icon, row_box) = icons[0];
                assert!(icon.size.width >= px(16.), "{at} {name}: {icon:?}");
                assert!(
                    icon.left() >= row_box.left() - px(0.5)
                        && icon.top() >= row_box.top() - px(0.5)
                        && icon.right() <= row_box.right() + px(1.)
                        && icon.bottom() <= row_box.bottom() + px(1.),
                    "{at} {name}: {icon:?} inside {row_box:?}"
                );
                for other in PACKS.into_iter().filter(|p| *p != want) {
                    assert!(
                        found_in(cx, &fx, &row, &mark(other)).is_empty(),
                        "{at} {name}"
                    );
                }
                let html = found_in(cx, &fx, &row, "icon-html");
                assert_eq!(
                    html.len(),
                    usize::from(*name == "index.html"),
                    "{at} {name}"
                );
            }
            let panes = panes(cx, &fx);
            let surfaces: Vec<layout::Surface> = cx
                .update_window(fx.handle, |_, w, cx| {
                    panes
                        .iter()
                        .map(|p| layout::pane_surface(w, p.read(cx), cx))
                        .collect()
                })
                .unwrap();
            for surface in &surfaces {
                layout::assert_clean(surface, &at);
            }
        }
    }
}

/// `special-folder-icons-everywhere.spec`: Miller's entries and the tab
/// bar draw a special folder in the chosen pack too.
#[gpui_kit::test]
fn special_folders_follow_the_pack_in_miller_and_the_tab_bar(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // Open `src`: the tab names it and draws its special folder, and
    // Miller's column for the parent lists it.
    let src = s(&fx.root.join("src"));
    cx.update(|cx| {
        fx.ws.update(cx, |ws, cx| {
            ws.active_pane().update(cx, |p, cx| p.navigate(&src, cx));
        })
    });
    settle(cx, &fx);
    run(cx, &fx, CommandId::ToggleMillerColumns);
    for want in PACKS {
        set(cx, &fx, "light", want.id());
        let entry = format!("miller-entry-{src}");
        assert_eq!(
            found_in(cx, &fx, &entry, &mark(want)).len(),
            1,
            "{want:?} Miller"
        );
        let tabs = cx
            .update_window(fx.handle, |_, w, _| {
                let tab = gpui_kit::ElementId::from(("tab", 0usize));
                let mark = gpui_kit::ElementId::from(SharedString::from(mark(want)));
                gpui_kit::base::test_support::snapshots(w)
                    .iter()
                    .filter(|e| e.path().contains(&tab) && e.path().last() == Some(&mark))
                    .count()
            })
            .unwrap();
        // macOS keeps a lone tab in its native title bar: no tab to draw on.
        if !cfg!(target_os = "macos") {
            assert_eq!(tabs, 1, "{want:?}: the tab's special folder");
        }
    }
    // Bookmarked and recent folders take the pack's
    // icon in the sidebar (`NamedFolderIcon.svelte`). Recent lists only
    // folders that are not bookmarked.
    let plain = s(&fx.root.join("plain"));
    let (docs, other) = (fx.root.join("docs"), fx.root.join("other"));
    std::fs::create_dir(&docs).unwrap();
    std::fs::create_dir(&other).unwrap();
    cx.update(|cx| {
        AppState::update_store(cx, |st| {
            st.add_bookmark(&src);
            st.add_bookmark(&plain);
            st.record_access(&s(&docs), 1);
            st.record_access(&s(&other), 2);
        })
    });
    settle(cx, &fx);
    for want in PACKS {
        set(cx, &fx, "light", want.id());
        for section in ["Bookmarks", "Recent"] {
            let prefix = format!("side-{section}-");
            let marks = cx
                .update_window(fx.handle, |_, w, _| {
                    let mark = gpui_kit::ElementId::from(SharedString::from(mark(want)));
                    gpui_kit::base::test_support::snapshots(w)
                        .iter()
                        .filter(|e| {
                            e.path().last() == Some(&mark)
                                && e.path().iter().any(|p| p.to_string().starts_with(&prefix))
                        })
                        .count()
                })
                .unwrap();
            assert_eq!(marks, 2, "{want:?} {section}: every folder");
        }
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// `MillerColumns.svelte` hands each column entry to `FileIcon` whole: a
/// repository's folder carries the Git folder and emblem, and a linked
/// folder its arrow, in every pack, as in the file list. The flags are the
/// listing's own (`is_git_repo`, `is_symlink`).
#[cfg(unix)]
#[gpui_kit::test]
fn miller_entries_draw_repository_and_linked_folders(cx: &mut TestAppContext) {
    let fx = fixture_in(cx, &[], |root| {
        fs::create_dir(root.join("project")).unwrap();
        git(&root.join("project"), &["init", "-q"]);
        std::os::unix::fs::symlink(root.join("plain"), root.join("shortcut")).unwrap();
    });
    let src = s(&fx.root.join("src"));
    cx.update(|cx| {
        fx.ws.update(cx, |ws, cx| {
            ws.active_pane().update(cx, |p, cx| p.navigate(&src, cx));
        })
    });
    settle(cx, &fx);
    run(cx, &fx, CommandId::ToggleMillerColumns);
    let entry = |name: &str| format!("miller-entry-{}", s(&fx.root.join(name)));
    for want in PACKS {
        set(cx, &fx, "light", want.id());
        for (name, repo, linked) in [("project", 1, 0), ("shortcut", 0, 1), ("plain", 0, 0)] {
            let at = format!("{want:?} {name}");
            assert_eq!(
                found_in(cx, &fx, &entry(name), &mark(want)).len(),
                1,
                "{at}"
            );
            assert_eq!(
                found_in(cx, &fx, &entry(name), "git-repo-folder").len(),
                repo,
                "{at}: the repository's folder"
            );
            assert_eq!(
                found_in(cx, &fx, &entry(name), "linked-folder").len(),
                linked,
                "{at}: the linked folder"
            );
        }
    }
}

/// `special-folder-badges.spec`: in every pack and view, a special
/// folder's badge sits in its icon's bottom-left quarter, never under the
/// Folder Peek caret or the Git status chip.
#[gpui_kit::test]
fn special_folder_badges_clear_the_caret_and_the_git_chip(cx: &mut TestAppContext) {
    use explorer_gpui::domain::special_folders::{catppuccin_badge_box, folder_badge_box};
    let fx = fixture_in(cx, &[], |root| {
        git(root, &["init", "-q"]);
        fs::write(root.join("src").join("lib.rs"), "x").unwrap();
    });
    cx.update(|cx| {
        AppState::update_settings(cx, |s| {
            s.folder_peek = true;
            s.folder_peek_carets = true;
            s.show_git_status = true;
        })
    });
    settle(cx, &fx);
    let src = s(&fx.root.join("src"));
    let row = format!("entry-{src}");
    for want in PACKS {
        set(cx, &fx, "light", want.id());
        for view in [
            CommandId::ViewDetails,
            CommandId::ViewList,
            CommandId::ViewTiles,
        ] {
            run(cx, &fx, view);
            let at = format!("{want:?} {view:?}");
            let large = view == CommandId::ViewTiles;
            let icons = found_in(cx, &fx, &row, &mark(want));
            assert_eq!(icons.len(), 1, "{at}");
            let icon = icons[0].0;
            // The badge's square in the icon's viewBox, mapped to the window.
            let (b, view_units) = if want == IconPack::Catppuccin {
                (catppuccin_badge_box(large), 16.0)
            } else {
                (folder_badge_box(large), if large { 48.0 } else { 18.0 })
            };
            let k = f32::from(icon.size.width) / view_units;
            let (x0, y0) = (f32::from(icon.origin.x), f32::from(icon.origin.y));
            let badge = Bounds {
                origin: Point {
                    x: px(x0 + k * b.x),
                    y: px(y0 + k * b.y),
                },
                size: size(px(k * b.w), px(k * b.w)),
            };
            let centre = badge.center();
            let mid = icon.center();
            assert!(
                centre.x < mid.x && centre.y > mid.y,
                "{at}: bottom-left, {badge:?} in {icon:?}"
            );
            let overlaps = |a: Bounds<Pixels>, b: Bounds<Pixels>| {
                a.left() < b.right()
                    && b.left() < a.right()
                    && a.top() < b.bottom()
                    && b.top() < a.bottom()
            };
            for (part, id) in [
                ("caret", format!("caret-{src}")),
                ("git chip", format!("git-{src}")),
            ] {
                let found = found_in(cx, &fx, &row, &id);
                assert_eq!(found.len(), 1, "{at}: the {part} is drawn");
                assert!(
                    !overlaps(badge, found[0].0),
                    "{at}: badge {badge:?} under the {part} {:?}",
                    found[0].0
                );
            }
        }
    }
}

/// Follow Color Theme (`resolveIconTheme`): `iconTheme: default` draws the
/// colour theme's `--theme-icon-pack` (hacker suggests Minimal, Aurora
/// Material, a legacy `'default'` Classic), Material where it suggests
/// none; an explicit pack wins over any suggestion.
#[gpui_kit::test]
fn follow_color_theme_draws_the_themes_suggested_pack(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        &[
            (
                "legacy.css",
                r#"[data-theme="legacy"] { color-scheme: dark; --theme-name: "Legacy"; --theme-icon-pack: 'default'; }"#,
            ),
            (
                "ctp.css",
                r#"[data-theme="ctp"] { color-scheme: light; --theme-name: "Ctp"; --theme-icon-pack: "catppuccin"; }"#,
            ),
        ],
    );
    for (theme, want) in [
        ("light", IconPack::Material),
        ("hacker", IconPack::Minimal),
        ("aurora", IconPack::Material),
        ("legacy", IconPack::Classic),
        ("ctp", IconPack::Catppuccin),
    ] {
        set(cx, &fx, theme, "default");
        assert_eq!(pack(cx, &fx), want, "{theme}");
    }
    set(cx, &fx, "hacker", "classic");
    assert_eq!(pack(cx, &fx), IconPack::Classic, "an explicit pack wins");
    // A colour theme's preview moves Follow Color Theme with it.
    set(cx, &fx, "light", "default");
    cx.update_window(fx.handle, |_, w, cx| ui::theme::preview("hacker", w, cx))
        .unwrap();
    assert_eq!(
        pack(cx, &fx),
        IconPack::Minimal,
        "follows the previewed theme"
    );
}

/// `ThemePicker.svelte` in icon mode (Switch Icon Theme...): it lists the
/// four packs and Follow Color Theme, opens on the saved choice, previews
/// the highlighted pack live without saving it, Escape restores the saved
/// one, and Enter saves `iconTheme`. Each row shows its pack's four sample
/// icons inside the row.
#[gpui_kit::test]
fn switch_icon_theme_previews_commits_and_reverts(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::SwitchIconTheme);
    let picker = fx
        .ws
        .read_with(cx, |ws, _| ws.theme_picker())
        .expect("open");
    assert_eq!(
        picker.read_with(cx, |p, _| p.names()),
        [
            "Material",
            "Classic",
            "Minimal",
            "Catppuccin",
            "Pixel",
            "Follow Color Theme"
        ]
    );
    assert_eq!(
        picker.read_with(cx, |p, _| p.selected_id()).as_deref(),
        Some("default")
    );
    for (i, row_pack) in PACKS.into_iter().chain([IconPack::Material]).enumerate() {
        let icons = cx
            .update_window(fx.handle, |_, w, _| {
                let samples = gpui_kit::ElementId::from(("icon-samples", i));
                // Each sample sits in its own `icon-sample` box.
                let mark = gpui_kit::ElementId::from(SharedString::from(mark(row_pack)));
                gpui_kit::base::test_support::snapshots(w)
                    .iter()
                    .filter(|e| e.path().contains(&samples) && e.path().last() == Some(&mark))
                    .map(|e| e.bounds())
                    .collect::<Vec<_>>()
            })
            .unwrap();
        assert_eq!(icons.len(), 4, "row {i}: four {row_pack:?} samples");
        // The saved choice (Follow Color Theme) is the selected row.
        let option = if i == PACKS.len() {
            gpui_kit::ElementId::Name("theme-option-selected".into())
        } else {
            gpui_kit::ElementId::NamedInteger("theme-option".into(), i as u64)
        };
        let row_box = cx
            .update_window(fx.handle, |_, w, _| w.find(option).bounds())
            .unwrap();
        for icon in icons {
            assert_eq!(icon.size.width, px(16.), "row {i}");
            assert!(
                icon.left() >= row_box.left()
                    && icon.right() <= row_box.right()
                    && icon.top() >= row_box.top()
                    && icon.bottom() <= row_box.bottom(),
                "row {i}: {icon:?} inside {row_box:?}"
            );
        }
    }

    keys(cx, &fx, "up");
    assert_eq!(pack(cx, &fx), IconPack::Pixel, "previewed live");
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.icon_theme.clone()),
        "default",
        "not saved"
    );
    keys(cx, &fx, "escape");
    assert!(fx.ws.read_with(cx, |ws, _| ws.theme_picker().is_none()));
    assert_eq!(pack(cx, &fx), IconPack::Material, "reverted");

    run(cx, &fx, CommandId::SwitchIconTheme);
    cx.update_window(fx.handle, |_, w, cx| w.input("minimal", cx))
        .unwrap();
    settle(cx, &fx);
    keys(cx, &fx, "enter");
    assert!(fx.ws.read_with(cx, |ws, _| ws.theme_picker().is_none()));
    assert_eq!(
        pack(cx, &fx),
        IconPack::Minimal,
        "committed on the first attempt"
    );
    assert_eq!(saved_icon_theme(&fx).as_deref(), Some("minimal"));
}

/// The opaque colour at artwork units (`x`, `y`) of `art` rasterised at
/// `per` device pixels per unit of its `view`-unit box (BGRA).
fn pixel(cx: &mut TestAppContext, art: &Artwork, view: f32, per: f32, x: f32, y: f32) -> Rgba {
    let device = (view * per) as u32;
    let image = cx
        .update(|cx| rasterise(art, device, cx))
        .expect("rasterised");
    let w = image.size(0).width.0 as usize;
    let (px, py) = ((x * per) as usize, (y * per) as usize);
    let i = 4 * (py * w + px);
    let b = image.as_bytes(0).unwrap();
    Rgba(b[i + 2], b[i + 1], b[i], b[i + 3])
}

fn near(a: Rgba, b: Rgba, tol: i32) -> bool {
    [(a.0, b.0), (a.1, b.1), (a.2, b.2)]
        .iter()
        .all(|(x, y)| (*x as i32 - *y as i32).abs() <= tol)
}

/// What each pack paints (`FileIcon.svelte`, `FolderIcon.svelte`,
/// `CatppuccinFileIcon.svelte`, `SpecialFolderArt.svelte`): Classic's TS
/// badge in the theme's nearest to TypeScript blue and its large folder's white highlight;
/// Minimal's outline in the secondary text colour; Catppuccin's strokes in
/// Latte on a light theme and Mocha on a dark one; special-folder badges
/// ringed in the kind's hue mixed with the text (Classic), the folder ink
/// (Minimal), with Catppuccin's glyph in its own accent.
#[gpui_kit::test]
fn each_pack_paints_its_own_artwork(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let art = |cx: &mut TestAppContext, name: &str, is_dir: bool, size: f32| {
        cx.read(|cx| Artwork::for_entry(&Tokens::get(cx), name, is_dir, false, false, size, cx))
    };

    set(cx, &fx, "light", "classic");
    let tk = cx.read(Tokens::get);
    let badge = art(cx, "app.ts", false, 64.);
    assert_eq!(
        pixel(cx, &badge, 48., 2., 6., 6.),
        Rgba::hex(0x3178c6).in_palette(&tk.t.icon_palette()),
        "TS badge"
    );
    let folder = art(cx, "plain", true, 64.);
    // The front panel runs down to the folder colour, under a lit edge.
    let lit = pixel(cx, &folder, 48., 2., 24., 15.9);
    let body = pixel(cx, &folder, 48., 2., 24., 42.);
    assert!(near(body, tk.t.folder, 2), "Classic folder body: {body:?}");
    assert!(
        near(lit, tk.t.folder.shade(0.17, 0.8), 8),
        "Classic highlight: {lit:?}"
    );
    let src = art(cx, "src", true, 16.);
    let kind_ink = Rgba::hex(0x4caf50)
        .in_palette(&tk.t.icon_palette())
        .mix(tk.t.text_primary.over(tk.t.background), 70.);
    assert!(
        near(pixel(cx, &src, 18., 4., 0.75, 12.75), kind_ink, 2),
        "Classic badge ring"
    );

    set(cx, &fx, "light", "material");
    let tk = cx.read(Tokens::get);
    let folder = art(cx, "plain", true, 64.);
    let body = pixel(cx, &folder, 48., 2., 24., 42.);
    assert!(near(body, tk.t.folder, 2), "Material folder body: {body:?}");
    let ts = art(cx, "app.ts", false, 64.);
    assert_ne!(pixel(cx, &ts, 48., 2., 6., 6.), Rgba::hex(0x3178c6));

    set(cx, &fx, "light", "minimal");
    let tk = cx.read(Tokens::get);
    let notes = art(cx, "notes.txt", false, 16.);
    assert_eq!(
        pixel(cx, &notes, 18., 4., 4.5, 9.),
        tk.t.text_secondary,
        "Minimal ink"
    );
    let src = art(cx, "src", true, 16.);
    assert!(
        near(pixel(cx, &src, 18., 4., 0.75, 12.75), tk.t.folder, 2),
        "Minimal badge ring"
    );

    for (theme, accent) in [("light", 0x1e66f5), ("dark", 0x89b4fa)] {
        set(cx, &fx, theme, "catppuccin");
        let ts = art(cx, "app.ts", false, 16.);
        assert_eq!(
            pixel(cx, &ts, 16., 8., 8., 1.5),
            Rgba::hex(accent),
            "{theme}"
        );
    }
    set(cx, &fx, "light", "catppuccin");
    let src = art(cx, "src", true, 16.);
    // A point on the badge glyph's first chevron stroke.
    let green = pixel(cx, &src, 16., 16., 2.58, 9.78);
    assert!(
        near(green, Rgba::hex(0x40a02b), 24),
        "Catppuccin glyph: {green:?}"
    );
}

/// `FolderThumbnail.svelte`'s two folder layers: filled (Material,
/// Classic) the back panel is the shaded folder colour and the front flap
/// the folder colour under a light lip; outlined (Minimal, Catppuccin) both
/// have a bold outline in the folder colour and a faint fill of it, the
/// flap's over the window background (#2707). A repository's glyph and a link's arrow
/// lie on the flap.
#[gpui_kit::test]
fn photo_folder_previews_paint_filled_or_outlined(cx: &mut TestAppContext) {
    use explorer_gpui::domain::file_icons::{FolderDecoration, RepositoryGlyph};
    use explorer_gpui::domain::folder_preview::{back_layer_svg, front_layer_svg, PreviewPaint};
    let _fx = fixture(cx);
    let (folder, shade, surface) = (
        Rgba::hex(0xe8a800),
        Rgba::hex(0xbe8a00),
        Rgba::hex(0xffffff),
    );
    let (glyph, arrow) = (Rgba::hex(0x102030), Rgba::hex(0xff00ff));
    let paint = |outline, decoration| PreviewPaint {
        outline,
        folder: "#e8a800".into(),
        shade: "#be8a00".into(),
        surface: "#ffffff".into(),
        decoration,
        ink: match decoration {
            FolderDecoration::Repository => "#102030",
            _ => "#ff00ff",
        }
        .into(),
    };
    let at = |cx: &mut TestAppContext, svg: String, x: f32, y: f32| {
        let art = Artwork::Markup {
            key: svg.clone(),
            svg,
        };
        pixel(cx, &art, 48.0, 4.0, x, y)
    };
    let filled = paint(false, FolderDecoration::None);
    assert!(near(at(cx, back_layer_svg(&filled), 24.0, 25.0), shade, 2));
    assert!(near(
        at(cx, front_layer_svg(&filled), 24.0, 42.0),
        folder,
        2
    ));
    assert!(
        !near(at(cx, front_layer_svg(&filled), 24.0, 36.2), folder, 8),
        "the lip"
    );

    let outlined = paint(true, FolderDecoration::None);
    let back = at(cx, back_layer_svg(&outlined), 24.0, 25.0);
    assert!((1..64).contains(&back.3), "a faint fill: {back:?}");
    let front = front_layer_svg(&outlined);
    let flap = at(cx, front.clone(), 24.0, 36.5);
    assert_eq!(flap.3, 255, "photos do not show through the flap");
    assert!(near(flap, surface, 32), "faintly filled too: {flap:?}");
    for (layer, x, y) in [
        (back_layer_svg(&outlined), 4.0, 25.0),
        (front.clone(), 4.0, 25.0),
        (front, 24.0, 41.5),
    ] {
        assert!(
            near(at(cx, layer, x, y), folder, 2),
            "the outline at {x}, {y}"
        );
    }

    for outline in [false, true] {
        let (x, y, _) = RepositoryGlyph::thumbnail(outline).nodes()[2];
        let repo = front_layer_svg(&paint(outline, FolderDecoration::Repository));
        assert!(near(at(cx, repo, x, y), glyph, 4), "{outline}: the glyph");
        let link = front_layer_svg(&paint(outline, FolderDecoration::Linked));
        assert!(
            near(at(cx, link, 24.0, 28.0), arrow, 4),
            "{outline}: the arrow"
        );
        let plain = front_layer_svg(&paint(outline, FolderDecoration::None));
        assert_eq!(
            at(cx, plain, 24.0, 28.0).3,
            0,
            "{outline}: nothing over a plain folder's photos"
        );
    }
}

/// `plugin-file-icons-columns.spec` (the icon half, #1523): with the demo
/// plugin on, its `.demorec` artwork replaces every pack's icon for such
/// files in Details, List and Tiles, never for a folder of that name, and
/// the Details Type column shows its type name; turning the plugin off
/// gives the pack its icon back. The drawn artwork is the plugin's own
/// markup (`DEMO_ICON`'s blue body).
#[gpui_kit::test]
fn a_plugins_file_icon_wins_over_every_pack(cx: &mut TestAppContext) {
    let fx = fixture_in(cx, &[], |root| {
        fs::write(root.join("final-game.demorec"), "x").unwrap();
        fs::create_dir(root.join("archive.demorec")).unwrap();
    });
    cx.update(|cx| {
        use explorer_gpui::domain::contributions::{FileIcon, Owner};
        const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect x="3" y="5" width="26" height="22" rx="4" fill="#2b5fd9"/><path d="M13 11l9 5-9 5z" fill="#fff"/></svg>"##;
        let r = &mut cx.global_mut::<AppState>().plugins.registry;
        r.add_owner(Owner {
            id: "test-icon".into(),
            name: "Test Icon".into(),
            position: 99,
        });
        let icon = FileIcon::new("test.recording", &["demorec"], ICON, Some("Demo recording")).unwrap();
        r.register(ui::plugins::file_icon("test-icon", "test.recording", icon)).unwrap();
        cx.refresh_windows();
    });
    settle(cx, &fx);
    let row = |name: &str| format!("entry-{}", s(&fx.root.join(name)));
    let type_text = |cx: &mut TestAppContext, name: &str| {
        let scope = gpui_kit::ElementId::from(SharedString::from(row(name)));
        cx.update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.visible() && t.path().contains(&scope))
                .map(|t| t.text().to_string())
                .collect::<Vec<_>>()
        })
        .unwrap()
    };
    for want in PACKS {
        set(cx, &fx, "light", want.id());
        for view in [
            CommandId::ViewDetails,
            CommandId::ViewList,
            CommandId::ViewTiles,
        ] {
            run(cx, &fx, view);
            let at = format!("{want:?} {view:?}");
            let game = row("final-game.demorec");
            assert_eq!(
                found_in(cx, &fx, &game, "plugin-file-icon").len(),
                1,
                "{at}"
            );
            assert!(found_in(cx, &fx, &game, &mark(want)).is_empty(), "{at}");
            let folder = row("archive.demorec");
            assert!(
                found_in(cx, &fx, &folder, "plugin-file-icon").is_empty(),
                "{at}"
            );
            assert_eq!(found_in(cx, &fx, &folder, &mark(want)).len(), 1, "{at}");
            let other = row("notes.txt");
            assert!(
                found_in(cx, &fx, &other, "plugin-file-icon").is_empty(),
                "{at}"
            );
        }
    }
    run(cx, &fx, CommandId::ViewDetails);
    assert!(type_text(cx, "final-game.demorec").contains(&"Demo recording".to_string()));
    assert!(!type_text(cx, "notes.txt").contains(&"Demo recording".to_string()));
    let art = cx.read(|cx| {
        Artwork::for_entry(
            &Tokens::get(cx),
            "final-game.demorec",
            false,
            false,
            false,
            16.,
            cx,
        )
    });
    assert!(near(
        pixel(cx, &art, 32.0, 4.0, 6.0, 8.0),
        Rgba::hex(0x2b5fd9),
        3
    ));

    cx.update(|cx| {
        cx.global_mut::<AppState>()
            .plugins
            .registry
            .dispose("test-icon");
        cx.refresh_windows();
    });
    settle(cx, &fx);
    let game = row("final-game.demorec");
    assert!(
        found_in(cx, &fx, &game, "plugin-file-icon").is_empty(),
        "off"
    );
    assert_eq!(
        found_in(cx, &fx, &game, &mark(PACKS[PACKS.len() - 1])).len(),
        1
    );
    assert!(!type_text(cx, "final-game.demorec").contains(&"Demo recording".to_string()));
}

/// The marks of `pack` drawn in window `handle`'s rows.
fn marks_in(cx: &mut TestAppContext, handle: AnyWindowHandle, pack: IconPack) -> usize {
    let mark = gpui_kit::ElementId::from(SharedString::from(mark(pack)));
    cx.update_window(handle, |_, w, _| {
        gpui_kit::base::test_support::snapshots(w)
            .iter()
            .filter(|e| {
                e.visible()
                    && e.path().last() == Some(&mark)
                    && e.path().iter().any(|p| p.to_string().starts_with("entry-"))
            })
            .count()
    })
    .unwrap()
}

/// `iconThemeStore.previewTheme` is each window's own: a pack previewed in
/// one window's Switch Icon Theme... is drawn there only, and closing that
/// window without committing leaves every other window, and the next one
/// opened, on the saved pack.
#[gpui_kit::test]
fn an_icon_preview_belongs_to_its_window_and_ends_with_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let start = s(&fx.root);
    let (other, _) = open_window(cx, &start);
    common::settle(cx, other, 3);
    run(cx, &fx, CommandId::SwitchIconTheme);
    keys(cx, &fx, "up");
    common::settle(cx, other, 3);
    assert!(
        marks_in(cx, fx.handle, IconPack::Pixel) > 0,
        "previewed here"
    );
    assert_eq!(marks_in(cx, other, IconPack::Pixel), 0, "not there");
    assert!(marks_in(cx, other, IconPack::Material) > 0);

    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
    common::settle(cx, other, 3);
    assert_eq!(marks_in(cx, other, IconPack::Pixel), 0);
    assert!(marks_in(cx, other, IconPack::Material) > 0);
    let (next, _) = open_window(cx, &start);
    common::settle(cx, next, 3);
    assert_eq!(marks_in(cx, next, IconPack::Pixel), 0, "a new window");
    assert!(marks_in(cx, next, IconPack::Material) > 0);
    assert_eq!(saved_icon_theme(&fx), None, "nothing saved");
}
