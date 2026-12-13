//! Icon packs (`RM-24`): `e2e/default-file-icons.spec.ts`,
//! `special-folder-icons.spec.ts`, `special-folder-badges.spec.ts`,
//! `special-folder-icons-everywhere.spec.ts` and the Classic, Minimal and
//! Catppuccin halves of `html-document-icons.spec.ts`. The Material,
//! Classic, Minimal and Catppuccin packs, Follow Color Theme
//! (`--theme-icon-pack`) and Switch Icon Theme... with its preview and
//! revert. Assertions read the pack each surface draws (its
//! `data-icon-theme` mark), the pixels its artwork rasterises to, and the
//! saved `settings.json`.

mod common;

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
    explorer_gpui::domain::wire::to_wire(p)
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
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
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
    let start = s(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(config.join("gpui-state.json")));
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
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
    });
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

fn pack(cx: &mut TestAppContext) -> IconPack {
    cx.read(|cx| Tokens::get(cx).icon_pack)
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

const PACKS: [IconPack; 4] = [
    IconPack::Material,
    IconPack::Classic,
    IconPack::Minimal,
    IconPack::Catppuccin,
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
        assert_eq!(pack(cx), want);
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
        assert_eq!(tabs, 1, "{want:?}: the tab's special folder");
    }
    // Bookmarked and recent special folders, and only they, take the pack's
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
            assert_eq!(marks, 1, "{want:?} {section}: the special folder only");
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
        assert_eq!(pack(cx), want, "{theme}");
    }
    set(cx, &fx, "hacker", "classic");
    assert_eq!(pack(cx), IconPack::Classic, "an explicit pack wins");
    // A colour theme's preview moves Follow Color Theme with it.
    set(cx, &fx, "light", "default");
    cx.update_window(fx.handle, |_, w, cx| ui::theme::preview("hacker", w, cx))
        .unwrap();
    assert_eq!(pack(cx), IconPack::Minimal, "follows the previewed theme");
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
        let option = if i == 4 {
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
    assert_eq!(pack(cx), IconPack::Catppuccin, "previewed live");
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.icon_theme.clone()),
        "default",
        "not saved"
    );
    keys(cx, &fx, "escape");
    assert!(fx.ws.read_with(cx, |ws, _| ws.theme_picker().is_none()));
    assert_eq!(pack(cx), IconPack::Material, "reverted");

    run(cx, &fx, CommandId::SwitchIconTheme);
    cx.update_window(fx.handle, |_, w, cx| w.input("minimal", cx))
        .unwrap();
    settle(cx, &fx);
    keys(cx, &fx, "enter");
    assert!(fx.ws.read_with(cx, |ws, _| ws.theme_picker().is_none()));
    assert_eq!(
        pack(cx),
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
/// badge in TypeScript blue and its large folder's white highlight;
/// Minimal's outline in the secondary text colour; Catppuccin's strokes in
/// Latte on a light theme and Mocha on a dark one; special-folder badges
/// ringed in the kind's hue mixed with the text (Classic), the folder ink
/// (Minimal), with Catppuccin's glyph in its own accent.
#[gpui_kit::test]
fn each_pack_paints_its_own_artwork(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let art = |cx: &mut TestAppContext, name: &str, is_dir: bool, size: f32| {
        let tk = cx.read(Tokens::get);
        Artwork::for_entry(&tk, name, is_dir, false, false, size)
    };

    set(cx, &fx, "light", "classic");
    let tk = cx.read(Tokens::get);
    let badge = art(cx, "app.ts", false, 64.);
    assert_eq!(
        pixel(cx, &badge, 48., 2., 6., 6.),
        Rgba::hex(0x3178c6),
        "TS badge"
    );
    let folder = art(cx, "plain", true, 64.);
    let highlight = pixel(cx, &folder, 48., 2., 24., 19.);
    let body = pixel(cx, &folder, 48., 2., 24., 30.);
    assert_eq!(body, tk.t.folder, "Classic folder body");
    assert!(
        near(highlight, Rgba(255, 255, 255, 255).mix(tk.t.folder, 25.), 2),
        "Classic highlight: {highlight:?}"
    );
    let src = art(cx, "src", true, 16.);
    let kind_ink = Rgba::hex(0x4caf50).mix(tk.t.text_primary.over(tk.t.background), 70.);
    assert!(
        near(pixel(cx, &src, 18., 4., 0.75, 12.75), kind_ink, 2),
        "Classic badge ring"
    );

    set(cx, &fx, "light", "material");
    let tk = cx.read(Tokens::get);
    let folder = art(cx, "plain", true, 64.);
    assert_eq!(
        pixel(cx, &folder, 48., 2., 24., 19.),
        tk.t.folder,
        "no highlight"
    );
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
