//! Headless tests for the preview pane: real files in a temp dir, the real
//! workspace, simulated input. Each test asserts what the preview shows for
//! a selection (content, header, info rows, layout), not internal state.

use crate::common;

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::preview::InfoRow;
use explorer_gpui::model::preview::PreviewContent;
use explorer_gpui::model::svg_raster::{Helper, FAULTS_ENV};
use explorer_gpui::model::svg_worker::{Outcome, SvgWorker};
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::preview::PreviewView;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt};
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, InputEvent as _, Point,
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

/// root/{docs/inner/{a.txt,b.txt}, empty/, bad.csv, blob.bin, bundle.zip,
/// data.csv, long.rs, my file.txt, notes.txt, pic1.png, pic2.png, readme.md}
fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, |_| {})
}

/// [`fixture`] with `configure` applied to the app state before it starts.
fn fixture_with(cx: &mut TestAppContext, configure: impl FnOnce(&mut AppState)) -> Fixture {
    private_cache();
    // Image renditions are made on the platform runtime, in real time.
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir_all(root.join("docs/inner")).unwrap();
    fs::write(root.join("docs/inner/a.txt"), "a").unwrap();
    fs::write(root.join("docs/inner/b.txt"), "b").unwrap();
    fs::create_dir(root.join("empty")).unwrap();
    fs::write(root.join("bad.csv"), "a,b\n1,2,3\n").unwrap();
    fs::write(root.join("blob.bin"), [0u8, 1, 2]).unwrap();
    fs::write(
        root.join("data.csv"),
        "name,age\nAda,36\n\"Lovelace, A\",37\n",
    )
    .unwrap();
    fs::write(root.join("long.rs"), "fn x() {}\n".repeat(300)).unwrap();
    fs::write(root.join("my file.txt"), "spaced").unwrap();
    fs::write(root.join("notes.txt"), "hello\nworld").unwrap();
    fs::write(root.join("readme.md"), "# Title\n\nBody").unwrap();
    image::RgbaImage::new(1500, 1000)
        .save(root.join("pic1.png"))
        .unwrap();
    image::RgbaImage::new(4, 5)
        .save(root.join("pic2.png"))
        .unwrap();
    let mut zw = zip::ZipWriter::new(fs::File::create(root.join("bundle.zip")).unwrap());
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for name in ["pkg/readme.txt", "pkg/src/main.rs"] {
        zw.start_file(name, opts).unwrap();
        zw.write_all(b"x").unwrap();
    }
    zw.finish().unwrap();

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
        state.svg = Arc::new(SvgWorker::new(Some(svg_helper())));
        configure(&mut state);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1200.), px(800.)),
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
    fx
}

/// The shell's binary as the SVG rasteriser (the test binary is not it),
/// its debug-only faults armed with a fresh scratch folder.
fn svg_helper() -> Helper {
    let scratch = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap()
        .keep();
    Helper::at(env!("CARGO_BIN_EXE_explorer-gpui")).with_env(FAULTS_ENV, scratch)
}

/// The shared rendition service writes its cache under `XDG_CACHE_HOME`:
/// a private directory, so tests never touch the user's cache.
fn private_cache() {
    // Under the target directory (`CARGO_TARGET_TMPDIR`), so runs do not
    // leave directories in /tmp; keys carry each fixture's own temp path.
    static HOME: std::sync::Once = std::sync::Once::new();
    HOME.call_once(|| {
        std::env::set_var(
            "XDG_CACHE_HOME",
            std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("xdg-cache"),
        );
    });
}

/// Runs the scheduler and draws, then waits (in real time, up to 10 s) for
/// a preview load to finish: an image's rendition is made off GPUI's
/// scheduler.
fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    for _ in 0..1000 {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
                .unwrap();
        }
        if !preview(cx, fx, |p| p.is_loading()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the preview never finished loading");
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

/// Lets any type-ahead burst lapse (Space would extend it).
fn lapse(cx: &mut TestAppContext, fx: &Fixture) {
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, fx);
}

/// Type-ahead selection, then lets the burst lapse.
fn select(cx: &mut TestAppContext, fx: &Fixture, prefix: &str) {
    lapse(cx, fx);
    let strokes: Vec<String> = prefix.chars().map(String::from).collect();
    keys(cx, fx, &strokes.join(" "));
    lapse(cx, fx);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

fn with_window<R>(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.update_window(fx.handle, |_, w, cx| f(w, cx)).unwrap()
}

fn preview<R>(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&PreviewView) -> R) -> R {
    fx.ws.read_with(cx, |ws, cx| f(ws.preview().read(cx)))
}

fn content(cx: &mut TestAppContext, fx: &Fixture) -> PreviewContent {
    preview(cx, fx, |p| p.content().clone())
}

fn shown(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) -> bool {
    with_window(cx, fx, |w, _| w.try_find(id).is_some())
}

fn labelled(cx: &mut TestAppContext, fx: &Fixture, label: &str) -> bool {
    with_window(cx, fx, |w, _| w.try_find_by_label(label).is_some())
}

fn info(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(String, String)> {
    preview(cx, fx, |p| p.info())
        .into_iter()
        .map(|InfoRow { label, value }| (label.to_string(), value))
        .collect()
}

fn selected_name(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .state
            .selected_entries()
            .into_iter()
            .map(|(p, _)| explorer_gpui::domain::paths::basename(&p).to_string())
            .collect()
    })
}

fn bounds(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) -> Bounds<gpui_kit::Pixels> {
    with_window(cx, fx, |w, _| w.find(id).bounds())
}

fn show_preview(cx: &mut TestAppContext, fx: &Fixture) {
    lapse(cx, fx);
    keys(cx, fx, "space");
    assert!(shown(cx, fx, "preview-pane"), "Space shows the preview");
}

// ── Docking ───────────────────────────────────────────────────────────────

/// `+page.svelte`: the navigation bar belongs to each `ExplorerPane`, and
/// the right dock is a sibling of the pane container. The preview therefore
/// runs the full height between the title row and the status bar, and the
/// address bar stops at the preview's left edge. A top dock sits above the
/// navigation bar; a bottom dock below the file list.
#[gpui_kit::test]
fn the_right_dock_runs_full_height_beside_the_navigation_bar(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    let dock = bounds(cx, &fx, "preview-dock");
    // The pane's box (`.explorer-pane`), whose 1px transparent border
    // frames the nav bar.
    let pane = bounds(cx, &fx, "explorer-pane");
    let nav = bounds(cx, &fx, "nav-bar");
    let status = bounds(cx, &fx, "status-bar");
    assert_eq!(
        dock.top(),
        pane.top(),
        "the dock starts level with the pane and its nav bar"
    );
    assert_eq!(nav.top(), pane.top() + px(1.));
    assert_eq!(dock.bottom(), status.top(), "and ends at the status bar");
    assert_eq!(pane.right(), dock.left(), "the pane stops at the dock");
    assert_eq!(
        nav.right(),
        pane.right() - px(1.),
        "and its nav bar with it"
    );
    let column = bounds(cx, &fx, "pane-column");
    assert_eq!(column.right(), dock.left());
    assert_eq!(
        nav.left(),
        column.left() + px(1.),
        "the nav bar spans its pane column, inside the pane's border"
    );

    run(cx, &fx, CommandId::PreviewPanePositionTop);
    let dock = bounds(cx, &fx, "preview-dock");
    let pane = bounds(cx, &fx, "explorer-pane");
    assert_eq!(
        dock.bottom(),
        pane.top(),
        "a top dock sits above the pane and its nav bar"
    );
    assert_eq!(dock.left(), pane.left(), "both span the centre column");
    assert_eq!(dock.right(), pane.right());

    run(cx, &fx, CommandId::PreviewPanePositionBottom);
    let dock = bounds(cx, &fx, "preview-dock");
    let column = bounds(cx, &fx, "pane-column");
    assert_eq!(
        dock.top(),
        column.bottom(),
        "a bottom dock sits under the pane"
    );
}

// ── Toggle and selection ──────────────────────────────────────────────────

#[gpui_kit::test]
fn space_toggles_the_preview_which_follows_the_selection(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "no");
    assert!(!shown(cx, &fx, "preview-pane"), "hidden by default");
    assert_eq!(
        content(cx, &fx),
        PreviewContent::Empty,
        "a hidden preview reads nothing"
    );
    show_preview(cx, &fx);
    assert_eq!(
        content(cx, &fx),
        PreviewContent::Text {
            text: "hello\nworld".into(),
            truncated: None
        }
    );
    assert!(labelled(cx, &fx, "notes.txt"), "header shows the name");
    assert!(labelled(cx, &fx, "Text Document"), "and the type badge");
    assert!(labelled(cx, &fx, "Size: 11 bytes"));
    assert!(fx
        .ws
        .read_with(cx, |_, cx| AppState::get(cx).settings.show_preview_pane));

    select(cx, &fx, "re");
    assert!(
        matches!(content(cx, &fx), PreviewContent::Markdown { source, .. } if source == "# Title\n\nBody")
    );
    assert!(labelled(cx, &fx, "readme.md"));

    keys(cx, &fx, "ctrl-a");
    assert_eq!(content(cx, &fx), PreviewContent::Empty, "several selected");
    assert!(labelled(cx, &fx, "Select a file to preview"));
    keys(cx, &fx, "escape");
    assert!(
        labelled(cx, &fx, "Select a file to preview"),
        "nothing selected"
    );

    keys(cx, &fx, "space");
    assert!(!shown(cx, &fx, "preview-pane"), "Space hides it again");
}

#[gpui_kit::test]
fn space_inside_a_type_ahead_extends_the_name_instead(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    lapse(cx, &fx);
    keys(cx, &fx, "m y space f");
    assert_eq!(selected_name(cx, &fx), ["my file.txt"]);
    assert!(!shown(cx, &fx, "preview-pane"), "the space did not toggle");
}

#[gpui_kit::test]
fn space_types_into_the_address_bar_then_toggles_back_in_the_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "no");
    keys(cx, &fx, "ctrl-l");
    keys(cx, &fx, "space");
    assert!(
        !shown(cx, &fx, "preview-pane"),
        "Space belongs to the field"
    );
    keys(cx, &fx, "escape");
    show_preview(cx, &fx);
}

#[gpui_kit::test]
fn the_palette_toggles_preview_and_preview_info(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "no");
    run(cx, &fx, CommandId::TogglePreviewPane);
    assert!(labelled(cx, &fx, "notes.txt"));
    run(cx, &fx, CommandId::TogglePreviewInfo);
    assert!(!labelled(cx, &fx, "notes.txt"), "no header");
    assert!(!labelled(cx, &fx, "Size: 11 bytes"), "no info rows");
    assert!(
        matches!(content(cx, &fx), PreviewContent::Text { .. }),
        "content stays"
    );
    run(cx, &fx, CommandId::TogglePreviewInfo);
    assert!(labelled(cx, &fx, "Size: 11 bytes"));
}

/// `preview-command.spec.ts` in each view: the palette's Toggle Preview
/// Pane (typed into its focused search input) shows and hides it, Space
/// types into the address bar but toggles the preview back in the list, a
/// type-ahead keeps its spaces without toggling, and Enter opens a focused
/// folder.
#[gpui_kit::test]
fn preview_commands_work_in_every_view(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let pane_path = |cx: &mut TestAppContext| {
        fx.ws.read_with(cx, |ws, cx| {
            ws.active_pane().read(cx).state.path().to_string()
        })
    };
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        let at = format!("{view:?}");
        select(cx, &fx, "no");
        for visible in [true, false] {
            keys(cx, &fx, "ctrl-shift-p");
            cx.simulate_input(fx.handle, "Toggle Preview Pane");
            settle(cx, &fx);
            keys(cx, &fx, "enter");
            assert_eq!(shown(cx, &fx, "preview-pane"), visible, "{at}: palette");
            if visible {
                assert!(
                    matches!(content(cx, &fx), PreviewContent::Text { ref text, .. } if text == "hello\nworld"),
                    "{at}"
                );
            }
        }

        keys(cx, &fx, "ctrl-l");
        keys(cx, &fx, "space");
        assert!(
            !shown(cx, &fx, "preview-pane"),
            "{at}: Space types into the field"
        );
        keys(cx, &fx, "escape");
        select(cx, &fx, "no");
        lapse(cx, &fx);
        keys(cx, &fx, "space");
        assert!(shown(cx, &fx, "preview-pane"), "{at}: Space shows it");
        assert!(
            matches!(content(cx, &fx), PreviewContent::Text { .. }),
            "{at}"
        );
        lapse(cx, &fx);
        keys(cx, &fx, "space");
        assert!(!shown(cx, &fx, "preview-pane"), "{at}: and hides it");

        lapse(cx, &fx);
        keys(cx, &fx, "m y space f");
        assert_eq!(selected_name(cx, &fx), ["my file.txt"], "{at}");
        assert!(
            !shown(cx, &fx, "preview-pane"),
            "{at}: the type-ahead kept its space"
        );

        select(cx, &fx, "docs");
        keys(cx, &fx, "enter");
        assert_eq!(
            pane_path(cx),
            s(&fx.root.join("docs")),
            "{at}: Enter opens the folder"
        );
        run(cx, &fx, CommandId::GoBack);
        assert_eq!(pane_path(cx), s(&fx.root), "{at}");
    }
}

// ── Formats ───────────────────────────────────────────────────────────────

#[gpui_kit::test]
fn images_show_with_their_pixel_size(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "pic1");
    assert_eq!(
        content(cx, &fx),
        PreviewContent::Image {
            path: s(&fx.root.join("pic1.png")),
            pixels: Some((1500, 1000)),
            // The first image is fitted to the default 2048 edge, which
            // 1500 pixels fit: it is its own original.
            rendition: None,
        }
    );
    assert!(shown(cx, &fx, "preview-image"));
    assert!(labelled(cx, &fx, "Pixels: 1500 \u{d7} 1000"));
    assert!(labelled(cx, &fx, "PNG Image"));
    // The picture's box stays inside the dock in a side and a short,
    // wide bottom dock alike.
    for dock in [
        CommandId::PreviewPanePositionRight,
        CommandId::PreviewPanePositionBottom,
    ] {
        run(cx, &fx, dock);
        let image = bounds(cx, &fx, "preview-image");
        let pane = bounds(cx, &fx, "preview-pane");
        assert!(
            image.origin.y >= pane.origin.y
                && image.origin.y + image.size.height <= pane.origin.y + pane.size.height
                && image.origin.x + image.size.width <= pane.origin.x + pane.size.width
                && image.size.height > px(0.),
            "{dock:?}: image {image:?} fits pane {pane:?}"
        );
        let aspect = f32::from(image.size.width) / f32::from(image.size.height);
        assert!(
            (aspect - 1.5).abs() < 0.02,
            "{dock:?}: keeps its shape ({aspect})"
        );
    }
}

/// A large image shows a display-sized rendition from the shared rendition
/// cache in the docked pane (#1054), with the source's own pixel size in the
/// info rows; fullscreen draws the original.
#[gpui_kit::test]
fn a_large_image_previews_a_rendition_and_fullscreen_the_original(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    // Lay the picture out once, so the next load is sized to the dock.
    select(cx, &fx, "pic2");
    let wide = fx.root.join("wide.png");
    image::RgbImage::from_pixel(3000, 1500, image::Rgb([30, 120, 200]))
        .save(&wide)
        .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    select(cx, &fx, "w");
    let original = s(&wide);
    let PreviewContent::Image {
        path,
        pixels,
        rendition: Some(rendition),
        ..
    } = content(cx, &fx)
    else {
        panic!("a rendition: {:?}", content(cx, &fx));
    };
    assert_eq!(
        (path.as_str(), pixels),
        (original.as_str(), Some((3000, 1500)))
    );
    let made = image::image_dimensions(explorer_gpui::domain::wire::native(&rendition)).unwrap();
    // Fitted to the bucket covering the dock's longest edge in device
    // pixels, below the source's size, keeping its shape.
    assert!(
        made.0 < 3000
            && explorer_gpui::domain::preview::RENDITION_EDGE_BUCKETS.contains(&made.0)
            && made.0 == made.1 * 2,
        "{made:?}"
    );
    assert_eq!(
        preview(cx, &fx, |p| p.image_source().map(str::to_string)),
        Some(rendition.clone())
    );
    assert!(
        labelled(cx, &fx, "Pixels: 3000 \u{d7} 1500"),
        "the source's size"
    );
    let image = bounds(cx, &fx, "preview-image");
    let aspect = f32::from(image.size.width) / f32::from(image.size.height);
    assert!((aspect - 2.0).abs() < 0.02, "keeps its shape ({aspect})");

    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    assert_eq!(
        preview(cx, &fx, |p| p.image_source().map(str::to_string)),
        Some(original),
        "fullscreen draws the original"
    );
    keys(cx, &fx, "escape");
    assert_eq!(
        preview(cx, &fx, |p| p.image_source().map(str::to_string)),
        Some(rendition)
    );
}

/// Fullscreen draws originals, so stepping through large images there
/// fetches no rendition (`needsFullResolution`); leaving fullscreen fetches
/// the docked picture's rendition then.
#[gpui_kit::test]
fn fullscreen_steps_fetch_no_rendition_until_the_dock_needs_one(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "pic2");
    // Wider than the largest bucket (3072), so even the fullscreen surface
    // would ask for a rendition.
    for name in ["wide-a.png", "wide-b.png"] {
        image::RgbImage::from_pixel(6400, 3200, image::Rgb([30, 120, 200]))
            .save(fx.root.join(name))
            .unwrap();
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    select(cx, &fx, "wide-a");
    assert!(
        matches!(
            content(cx, &fx),
            PreviewContent::Image {
                rendition: Some(_),
                ..
            }
        ),
        "docked: a rendition"
    );
    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    keys(cx, &fx, "right");
    settle(cx, &fx);
    let PreviewContent::Image {
        path, rendition, ..
    } = content(cx, &fx)
    else {
        panic!("{:?}", content(cx, &fx));
    };
    assert_eq!(path, s(&fx.root.join("wide-b.png")));
    assert_eq!(rendition, None, "fullscreen fetched no rendition");

    keys(cx, &fx, "escape");
    settle(cx, &fx);
    let PreviewContent::Image {
        path,
        rendition: Some(rendition),
        ..
    } = content(cx, &fx)
    else {
        panic!("docked again: {:?}", content(cx, &fx));
    };
    assert_eq!(path, s(&fx.root.join("wide-b.png")));
    assert_eq!(
        preview(cx, &fx, |p| p.image_source().map(str::to_string)),
        Some(rendition)
    );
}

/// Markdown frontmatter shows as a properties panel above the body (ADR
/// 0007): keys beside their values, lists as items, rows spanning the
/// panel with their key columns lined up. The header is not rendered as
/// Markdown, and a nested header falls back to plain Markdown.
#[gpui_kit::test]
fn markdown_frontmatter_shows_as_a_properties_panel(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(
        fx.root.join("zz-note.md"),
        "---\ntitle: Field notes\ntags: [rust, gpui]\n---\n# Heading\n",
    )
    .unwrap();
    fs::write(
        fx.root.join("zz-nested.md"),
        "---\nauthor:\n  name: Ada\n---\n# Nested\n",
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "zz-no");
    assert!(labelled(cx, &fx, "Properties"));
    let panel = bounds(cx, &fx, "preview-properties");
    let rows: Vec<_> = (0..2usize)
        .map(|i| with_window(cx, &fx, |w, _| w.find(("preview-property", i)).bounds()))
        .collect();
    let keys_: Vec<_> = (0..2usize)
        .map(|i| with_window(cx, &fx, |w, _| w.find(("preview-property-key", i)).bounds()))
        .collect();
    for row in &rows {
        assert!(
            (row.size.width - (panel.size.width - px(22.))).abs() <= px(1.),
            "row {row:?} spans the panel {panel:?}"
        );
    }
    assert_eq!(keys_[0].origin.x, keys_[1].origin.x, "keys line up");
    assert_eq!(keys_[0].size.width, keys_[1].size.width, "one key column");
    assert!(rows[0].origin.y < rows[1].origin.y);
    let shown = texts(cx, &fx);
    for want in ["title", "Field notes", "tags", "rust", "gpui"] {
        assert!(shown.iter().any(|t| t == want), "{want} in {shown:?}");
    }
    assert!(
        !shown.iter().any(|t| t.contains("title:")),
        "the header is not rendered as Markdown"
    );
    match content(cx, &fx) {
        PreviewContent::Markdown { source, .. } => assert_eq!(source, "# Heading\n"),
        other => panic!("{other:?}"),
    }

    select(cx, &fx, "zz-ne");
    assert!(!shown_id(cx, &fx, "preview-properties"), "nested: no panel");
    match content(cx, &fx) {
        PreviewContent::Markdown {
            properties, source, ..
        } => {
            assert!(properties.is_empty());
            assert!(source.starts_with("---"), "rendered as Markdown");
        }
        other => panic!("{other:?}"),
    }
}

/// `PreviewTextDocument.svelte`: headings in `--accent-light` (h1 at
/// 1.4167em of the 12px body, 1.3 line height, a 4px pad over a divider),
/// and a fenced block that keeps each line on one row and scrolls sideways
/// inside the pane, with no language label.
#[gpui_kit::test]
fn markdown_headings_and_code_blocks_draw_like_the_webview(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let long = format!("let s = \"{}\";", "x".repeat(400));
    let source = format!("# Title\n\nBody\n\n```rust\nfn main() {{}}\n{long}\n```\n");
    fs::write(fx.root.join("zz-code.md"), &source).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "zz-c");
    let heading = with_window(cx, &fx, |w, _| w.find(("md-heading", 0usize)).bounds());
    // 17px x 1.3 line, 4px padding, 1px rule.
    assert!(
        (f32::from(heading.size.height) - (17. * 1.3 + 5.)).abs() <= 1.,
        "h1 box: {heading:?}"
    );
    let offset = source.find("```").unwrap();
    let code = with_window(cx, &fx, |w, _| w.find(("md-code", offset)).bounds());
    let pane = bounds(cx, &fx, "preview-pane");
    assert!(
        code.left() >= pane.left() && code.right() <= pane.right(),
        "the block stays inside the pane: {code:?} in {pane:?}"
    );
    assert!(
        (heading.left() - code.left()).abs() <= px(0.5)
            && (heading.right() - code.right()).abs() <= px(0.5),
        "heading and block span the same column: {heading:?} / {code:?}"
    );
    let lines: Vec<_> = (0..2usize)
        .map(|i| {
            with_window(cx, &fx, |w, _| {
                w.within(gpui_kit::ElementId::from(("md-code", offset)))
                    .find(("md-code-line", i))
                    .bounds()
            })
        })
        .collect();
    for line in &lines {
        assert!(
            (f32::from(line.size.height) - 12. * 1.65).abs() <= 0.5,
            "one unwrapped row per line: {line:?}"
        );
    }
    assert_eq!(lines[0].top() + lines[0].size.height, lines[1].top());
    // 2 lines x 19.8 + 20px padding + 2px border + the 8px bar: the long
    // line did not wrap.
    assert!(
        (f32::from(code.size.height) - (2. * 12. * 1.65 + 22. + 8.)).abs() <= 1.,
        "no wrapping: {code:?}"
    );
    let drawn = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            // Not the table's cells, which scroll under the preview.
            .filter(|t| t.visible() && t.bounds().left() >= pane.left())
            .filter(|t| code.contains(&t.bounds().center()) || t.text().contains("xxxx"))
            .map(|t| (t.text().to_string(), t.bounds()))
            .collect::<Vec<_>>()
    });
    assert!(
        drawn.iter().all(|(t, _)| t == "fn main() {}" || t == &long),
        "only the code, no language label: {drawn:?}"
    );
    let wide = drawn
        .iter()
        .find(|(t, _)| t == &long)
        .expect("long line drawn");
    assert!(
        wide.1.size.width > code.size.width,
        "the long line overflows into the scroller: {wide:?}"
    );
}

/// The parity report's Markdown findings: a GFM table whose columns
/// collapsed to a word (`Colum/n`), a blockquote with no bar, and task
/// items drawn as large white boxes with no bullet. As
/// `PreviewTextDocument.svelte` draws them: the table shrinks to its
/// content (`display: block`) with a filled header row; the quote is inset
/// by a 3px accent bar and 12px; a task item keeps its list bullet and
/// shows a 13px checkbox before its text.
#[gpui_kit::test]
fn markdown_tables_quotes_and_task_lists_draw_like_the_webview(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let source = "## A checklist\n\n\
        - [x] Details, List and Tiles\n\
        - [ ] Folder Peek in every view\n\
        - Inline `code` and a [link](https://example.com)\n\n\
        > A blockquote that wraps onto a second line when the preview pane is narrow enough.\n\n\
        | Column | Value |\n| ------ | ----- |\n| alpha  | 1     |\n| beta   | 2     |\n";
    fs::write(fx.root.join("zz-notes.md"), source).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "zz-n");
    let doc = bounds(cx, &fx, "preview-document");
    let texts = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && doc.intersects(&t.bounds()))
            .map(|t| (t.text().to_string(), t.bounds()))
            .collect::<Vec<_>>()
    });
    let find = |needle: &str| {
        texts
            .iter()
            .find(|(t, _)| t.contains(needle))
            .map(|(_, b)| *b)
            .unwrap_or_else(|| panic!("{needle:?} drawn in {texts:#?}"))
    };
    let line = 12. * 1.65;
    // The table: header cells on one line, the table narrower than the
    // document, its two columns side by side.
    let column = find("Column");
    let value = find("Value");
    assert!(
        column.size.height < px(line + 2.),
        "`Column` stays on one line: {column:?}"
    );
    assert!(
        value.left() - column.right() < px(40.),
        "columns fit their content, not half the pane each: {column:?} / {value:?}"
    );
    // The blockquote: 16px document padding + 3px bar + 12px padding.
    let quote = find("A blockquote");
    assert!(
        (quote.left() - doc.left() - px(31.)).abs() < px(1.),
        "the quote's text sits after the bar and padding: {quote:?} in {doc:?}"
    );
    // Task items: WebKit's 12px box each, after the item's bullet.
    for i in 0..2usize {
        let b = with_window(cx, &fx, |w, _| {
            w.try_find(("md-task-box", i)).map(|e| e.bounds())
        })
        .unwrap_or_else(|| panic!("task box {i} drawn"));
        assert!(
            (b.size.width - px(12.)).abs() < px(0.5) && (b.size.height - px(12.)).abs() < px(0.5),
            "12px box: {b:?}"
        );
    }
    let bullets: Vec<_> = texts.iter().filter(|(t, _)| t == "•").collect();
    assert_eq!(bullets.len(), 3, "every item keeps its bullet: {texts:#?}");
    let first = find("Details, List");
    let boxed = with_window(cx, &fx, |w, _| w.find(("md-task-box", 0usize)).bounds());
    assert!(
        bullets[0].1.right() <= boxed.left() && boxed.right() <= first.left(),
        "bullet, box, text: {bullets:?} {boxed:?} {first:?}"
    );
    // Layout invariants: items and table columns inside the document,
    // none overlapping, each box inside its item, every text in its cell.
    use common::layout::{self, Axis, Rect, Role};
    let surface = with_window(cx, &fx, |w, _| {
        layout::collect(
            w,
            "markdown preview",
            &["preview-document"],
            Rect::of(doc),
            Axis::Y,
            |id| {
                if id.starts_with("md-task-item-") || id.starts_with("md-cell-") {
                    Some(Role::Item)
                } else if id.starts_with("md-task-box-") {
                    Some(Role::Part)
                } else if id.starts_with("md-table-") {
                    Some(Role::Clip)
                } else {
                    None
                }
            },
        )
    });
    assert!(surface.nodes.len() >= 6, "{:?}", surface.nodes);
    layout::assert_clean(&surface, "markdown preview");
}

/// PS-38, polish #38: a Markdown table is `display: block; overflow-x:
/// auto` around the table's own auto layout, so a table wider than the
/// pane first wraps its cells (each column keeps at least its longest word)
/// and only scrolls sideways once even its words do not fit. GPUI kept
/// every cell on one line, so a sentence in a cell always scrolled. Rows
/// still line up: a wrapped cell makes its whole row taller, and every
/// column's cells share their edges.
#[gpui_kit::test]
fn markdown_table_cells_wrap_before_the_table_scrolls(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = fixture(cx);
    let sentence = "Shows a folder's contents in a popover when the pointer rests on it, \
        without opening it in the pane";
    fs::write(
        fx.root.join("zz-prose.md"),
        format!("| Setting | What it does |\n| --- | --- |\n| Folder peek | {sentence} |\n| Zoom | 1 |\n"),
    )
    .unwrap();
    let word = "an_unbreakable_identifier_much_wider_than_any_preview_dock_is";
    fs::write(
        fx.root.join("zz-words.md"),
        format!("| Key | Value |\n| --- | --- |\n| id | {word} |\n"),
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    let cell = |cx: &mut TestAppContext, i: usize| {
        with_window(cx, &fx, |w, _| {
            w.try_find(("md-cell", i)).map(|e| e.bounds())
        })
        .unwrap_or_else(|| panic!("cell {i} drawn"))
    };
    let text_of = |cx: &mut TestAppContext, needle: &str| {
        let doc = bounds(cx, &fx, "preview-document");
        with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.visible() && doc.intersects(&t.bounds()))
                .find(|t| t.text().contains(needle))
                .map(|t| t.bounds())
        })
        .unwrap_or_else(|| panic!("{needle:?} drawn"))
    };
    for (width, zoom) in [(0., 100u32), (0., 150), (220., 100), (420., 100)] {
        update_settings(cx, &fx, |s| {
            s.zoom_level = f64::from(zoom);
            s.preview_pane_width = width;
        });
        let at = format!("a {width}px dock at {zoom}%");
        let z = zoom as f32 / 100.;
        let line = px(12. * 1.65 * z);
        select(cx, &fx, "zz-p");
        let doc = bounds(cx, &fx, "preview-document");
        // The table is the document's first block, at source offset 0.
        let table = with_window(cx, &fx, |w, _| w.find(("md-table", 0usize)).bounds());
        // The sentence wraps inside its cell; the table fits the document.
        let prose = text_of(cx, "Shows a folder");
        assert!(
            prose.size.height > line * 1.5,
            "{at}: the sentence wraps: {prose:?}"
        );
        let cells: Vec<_> = (0..6).map(|i| cell(cx, i)).collect();
        assert!(
            cells[5].right() <= doc.right() + px(0.5) && table.right() <= doc.right() + px(0.5),
            "{at}: the table fits the document, no sideways scroll: {cells:?} in {doc:?}"
        );
        assert!(
            cells[3].left() >= prose.left() - px(9. * z) && prose.right() <= cells[3].right(),
            "{at}: the sentence lies in its cell: {prose:?} {:?}",
            cells[3]
        );
        // Rows line up: cells of a row share top and bottom; columns
        // share left and right; the row with the sentence is the tallest.
        for r in 0..3 {
            let (a, b) = (cells[2 * r], cells[2 * r + 1]);
            assert!(
                (a.top() - b.top()).abs() < px(0.5) && (a.bottom() - b.bottom()).abs() < px(0.5),
                "{at}: row {r} lines up: {a:?} {b:?}"
            );
            assert!(
                (a.right() - b.left()).abs() < px(0.5),
                "{at}: row {r} has no gap"
            );
        }
        for c in 0..2 {
            for r in 1..3 {
                let (a, b) = (cells[c], cells[2 * r + c]);
                assert!(
                    (a.left() - b.left()).abs() < px(0.5)
                        && (a.right() - b.right()).abs() < px(0.5),
                    "{at}: column {c} lines up: {a:?} {b:?}"
                );
            }
        }
        assert!(
            cells[3].size.height > cells[5].size.height + line * 0.5,
            "{at}: the wrapped row grows: {cells:?}"
        );
        // The first column keeps its words whole.
        let setting = text_of(cx, "Folder peek");
        assert!(setting.size.height < line * 2.5, "{at}: {setting:?}");
        let surface = with_window(cx, &fx, |w, _| {
            layout::collect(
                w,
                "markdown table",
                &["preview-document"],
                Rect::of(doc),
                Axis::Y,
                |id| {
                    if id.starts_with("md-cell-") {
                        Some(Role::Item)
                    } else if id.starts_with("md-table-") {
                        Some(Role::Clip)
                    } else {
                        None
                    }
                },
            )
        });
        layout::assert_clean(&surface, &at);
        layout::assert_clean(&preview_surface(cx, &fx, &at), &at);

        // A word wider than the pane: the table scrolls, the word whole.
        select(cx, &fx, "zz-w");
        let doc = bounds(cx, &fx, "preview-document");
        let long = text_of(cx, word);
        assert!(
            long.size.height < line * 1.5,
            "{at}: the word stays whole: {long:?}"
        );
        let value = cell(cx, 3);
        assert!(
            value.right() > doc.right(),
            "{at}: the table runs past the pane and scrolls: {value:?} in {doc:?}"
        );
        assert!(
            (cell(cx, 1).right() - value.right()).abs() < px(0.5),
            "{at}: the header spans the scrolled column"
        );
        layout::assert_clean(&preview_surface(cx, &fx, &at), &at);
    }
}

/// PIX-2(f), `preview-markdown` of parity run 2026-12-13-143452, as
/// `PreviewTextDocument.svelte` draws `notes.md`: inline code in a list
/// item is a 1em chip with `padding: 1px 4px; border-radius: 3px` (GPUI drew
/// a square, unpadded highlight); a blockquote sits `margin: 8px 0` after
/// the list and keeps its paragraph's 6px bottom margin inside its
/// `2px` padding (GPUI's quote started 2px early and ended 6px early); a
/// code block wider than the pane grows the 8px horizontal bar under its
/// padding (`overflow-x: auto`), a fitting one none.
#[gpui_kit::test]
fn markdown_code_chips_quotes_and_code_bars_follow_the_webview(cx: &mut TestAppContext) {
    use common::paint::{painted_quads, same, top_paint, Paint};
    use gpui_kit::{font, SharedString, TextRun};
    let f32_bounds_of = |b: Bounds<gpui_kit::ScaledPixels>, scale: f32| {
        Bounds::new(
            point(b.origin.x.0 / scale, b.origin.y.0 / scale),
            size(b.size.width.0 / scale, b.size.height.0 / scale),
        )
    };
    let fx = fixture(cx);
    let long = format!("let s = \"{}\";", "x".repeat(400));
    let source = format!(
        "- [x] Done\n- Inline `code` and a [link](https://example.com)\n\n\
         > A quote.\n\n```rust\nfn main() {{}}\n{long}\n```\n\n```\nshort\n```\n"
    );
    fs::write(fx.root.join("zz-chip.md"), &source).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "zz-ch");
    settle(cx, &fx);
    let t = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
    let item = with_window(cx, &fx, |w, _| w.find(("md-task-item", 1usize)).bounds());

    // The chip: the code fill inside the item, 3px corners, `code` set at
    // the 12px body size with 4px each side.
    let code_w = with_window(cx, &fx, |w, cx| {
        let family =
            explorer_gpui::ui::theme::mono_stack(explorer_gpui::ui::theme::MonoStack::Preview, cx);
        let run = TextRun {
            len: 4,
            font: font(family),
            color: gpui_kit::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        f32::from(
            w.text_system()
                .shape_line(SharedString::from("code"), px(12.), &[run], None)
                .width,
        )
    });
    let (quads, scale) = painted_quads(cx, fx.handle);
    let fill = explorer_gpui::ui::theme::hsla(t.hover);
    let chip = quads
        .iter()
        .filter(|q| q.background.as_solid().is_some_and(|c| same(c, fill)))
        .map(|q| f32_bounds_of(q.bounds, scale))
        .find(|b| item.contains(&point(px(b.left() + 1.), px(b.top() + 1.))))
        .unwrap_or_else(|| panic!("a code chip inside {item:?}"));
    // Rounded by 3px: a corner's outermost pixel shows what is under the
    // chip, half a pixel in from the corner along both edges it is filled.
    let on = |x: f32, y: f32| match top_paint(&quads, scale, point(x, y)) {
        Some(Paint::Solid(c)) => same(c, fill),
        _ => false,
    };
    let (l, t0, r, b) = (chip.left(), chip.top(), chip.right(), chip.bottom());
    assert!(on(l + 6., t0 + 6.), "the chip is filled: {chip:?}");
    for (x, y) in [
        (l + 0.3, t0 + 0.3),
        (r - 0.3, t0 + 0.3),
        (l + 0.3, b - 0.3),
        (r - 0.3, b - 0.3),
    ] {
        assert!(!on(x, y), "a 3px corner at ({x}, {y}): {chip:?}");
    }
    assert!(
        on(l + 3., t0 + 0.5) && on(l + 0.5, t0 + 3.),
        "3px, not more: {chip:?}"
    );
    let chip_w = chip.size.width;
    assert!(
        // The test text system lays a run out to whole pixels.
        (chip_w - (code_w + 8.)).abs() <= 1.,
        "`code` at 1em plus 4px each side: {chip_w} for {code_w}"
    );

    // The quote: 8px after the item's line, 2px padding, text, then 6px +
    // 2px before the 8px gap to the code block.
    let texts = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible())
            .map(|t| (t.text().to_string(), t.bounds()))
            .collect::<Vec<_>>()
    });
    let quote = texts
        .iter()
        .find(|(t, _)| t.contains("A quote"))
        .map(|(_, b)| *b)
        .expect("quote drawn");
    let line = 12. * 1.65;
    let before = f32::from(quote.top() - item.top());
    assert!(
        (before - (line + 8. + 2.)).abs() <= 0.5,
        "the quote's text {before}px under the item's"
    );
    let offset = source.find("```rust").unwrap();
    let code = with_window(cx, &fx, |w, _| w.find(("md-code", offset)).bounds());
    let after = f32::from(code.top() - quote.bottom());
    assert!(
        (after - (6. + 2. + 8.)).abs() <= 0.5,
        "the code block {after}px under the quote's text"
    );

    // The overflowing block: 2 lines, 20px padding, 2px border and the 8px
    // bar; the fitting one has no bar.
    assert!(
        (f32::from(code.size.height) - (2. * line + 22. + 8.)).abs() <= 1.,
        "a bar under the long line: {code:?}"
    );
    let short = source.rfind("```\nshort").unwrap();
    let short = with_window(cx, &fx, |w, _| w.find(("md-code", short)).bounds());
    assert!(
        (f32::from(short.size.height) - (line + 22.)).abs() <= 1.,
        "no bar under a fitting block: {short:?}"
    );
    let strip = with_window(cx, &fx, |w, _| {
        w.within(gpui_kit::ElementId::from(("md-code", offset)))
            .try_find("scrollbar-strip")
            .map(|e| e.bounds())
    })
    .expect("the long block shows its bar");
    assert!(
        (strip.bottom() - code.bottom()).abs() <= px(1.5) && strip.left() >= code.left(),
        "the bar runs along the block's bottom: {strip:?} in {code:?}"
    );

    // Layout invariants: the blocks stack inside the document.
    use common::layout::{self, Axis, Rect, Role};
    let doc = bounds(cx, &fx, "preview-document");
    let surface = with_window(cx, &fx, |w, _| {
        layout::collect(
            w,
            "markdown blocks",
            &["preview-document"],
            Rect::of(doc),
            Axis::Y,
            |id| {
                let block = |p: &str| {
                    id.strip_prefix(p)
                        .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
                };
                if id == "md-code-body" {
                    Some(Role::Clip)
                } else {
                    (block("md-code-") || block("md-task-item-")).then_some(Role::Item)
                }
            },
        )
    });
    assert!(surface.nodes.len() >= 4, "{:?}", surface.nodes);
    // A code line runs on inside its sideways scroller, which clips it.
    let mut surface = surface;
    let nodes = surface.nodes.clone();
    surface.texts.retain(|t| {
        t.owner
            .is_none_or(|o| !layout::is_sideways_scroller(&nodes[o].id))
    });
    layout::assert_clean(&surface, "markdown blocks");
}

/// PIX-1213 (c), `preview-markdown` of parity run 2026-12-13: paragraphs are
/// `--text-secondary` (GPUI drew the theme's darker foreground), inline code
/// is a mono chip, a task item's box is the engine's half-opaque disabled
/// checkbox, list items sit at one collapsed 2px gap (`li { margin: 2px 0 }`:
/// 21.8px pitch, GPUI's 4px gaps made it 23.8px) and the properties panel's
/// rows take the 1.65 line height (`3px + 19.8px + 3px`).
#[gpui_kit::test]
fn markdown_paragraph_colour_code_chip_checkbox_and_rhythm_follow_the_webview(
    cx: &mut TestAppContext,
) {
    use common::paint::{paint_at, painted_quads, same, Paint};
    use explorer_gpui::ui::theme::hsla;
    let fx = fixture(cx);
    let source = "---\ntitle: Parity notes\ntags: [gpui, webview]\n---\n\
        Both shells should render this.\n\n\
        - [x] Done\n- [ ] Open\n- Inline `code` text\n";
    fs::write(fx.root.join("zz-m.md"), source).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "zz-m");
    let t = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);

    // Paragraph colour.
    let paragraph = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|x| x.text().contains("Both shells"))
            .map(|x| x.color())
    })
    .expect("the paragraph is drawn");
    assert!(
        same(paragraph, hsla(t.text_secondary)),
        "paragraphs are --text-secondary, not the foreground: {paragraph:?}"
    );

    // List rhythm: one 2px gap between items.
    let items: Vec<_> = (0..3usize)
        .map(|i| with_window(cx, &fx, |w, _| w.find(("md-task-item", i)).bounds()))
        .collect();
    for pair in items.windows(2) {
        let pitch = f32::from(pair[1].top() - pair[0].top());
        assert!(
            (pitch - (12. * 1.65 + 2.)).abs() <= 0.3,
            "item pitch {pitch}"
        );
    }

    // Task boxes: half opacity; unchecked white, checked WebKitGTK's
    // Adwaita accent whatever the theme's.
    let (quads, scale) = painted_quads(cx, fx.handle);
    let mut inside = |i: usize| {
        let b = with_window(cx, &fx, |w, _| w.find(("md-task-box", i)).bounds());
        gpui_kit::point(f32::from(b.left()) + 3.5, f32::from(b.center().y))
    };
    let mut fill = |i: usize| match quads
        .iter()
        .rev()
        .find_map(|q| paint_at(q, scale, inside(i)))
    {
        Some(Paint::Solid(c)) => c.to_rgb(),
        other => panic!("task box {i}: {other:?}"),
    };
    let (checked, open) = (fill(0), fill(1));
    assert!((checked.a - 0.5).abs() < 0.01 && (open.a - 0.5).abs() < 0.01);
    // Selenized-light capture: the open box is white, the checked one the
    // accent lightened (#91b3d8 over #ece3cc at half opacity).
    assert!(
        (open.r - 1.0).abs() < 0.01 && (open.g - 1.0).abs() < 0.01 && (open.b - 1.0).abs() < 0.01,
        "an open box is white: {open:?}"
    );
    assert!(
        [checked.r, checked.g, checked.b]
            .iter()
            .zip([0x35, 0x84, 0xe4])
            .all(|(c, w)| (c * 255. - w as f32).abs() < 1.),
        "a ticked box is #3584e4: {checked:?}"
    );
    // A dark scheme draws a dark control, not the white one.
    let dark = cx.read(|cx| AppState::get(cx).themes.tokens("dark", true));
    let (open_fill, _) = explorer_gpui::ui::markdown::native_checkbox_colors(&dark, false);
    assert!(
        hsla(open_fill).l < 0.5,
        "an open box in a dark theme is dark: {open_fill:?}"
    );

    // Properties rows: 3px + a 1.65 line + 3px; the second holds 1px-padded
    // tag pills (2px taller) under a 1px rule.
    let rows: Vec<_> = (0..2usize)
        .map(|i| with_window(cx, &fx, |w, _| w.find(("preview-property", i)).bounds()))
        .collect();
    let line = 12. * 1.65;
    assert!(
        (f32::from(rows[0].size.height) - (line + 6.)).abs() <= 0.5,
        "first row {:?}",
        rows[0]
    );
    assert!(
        (f32::from(rows[1].size.height) - (line + 9.)).abs() <= 0.5,
        "second row {:?}",
        rows[1]
    );
}

/// PIX-4(a), `preview-markdown` of parity run 2026-12-14-125409
/// (flexoki-light): the properties card and a table's header cells are
/// `--subtle-fill-secondary` and a tag pill `--subtle-fill-tertiary`, each
/// translucent over what is beneath: the WebView's card and header cells
/// were (210,215,212), the preview surface (230,228,217) under a 10% tint,
/// where GPUI tinted the window's background (232,236,232); its pills
/// (201,209,209) the 5% tint over the card, not (244,244,236).
#[gpui_kit::test]
fn markdown_tinted_surfaces_tint_the_preview_surface_beneath_them(cx: &mut TestAppContext) {
    use common::paint::{composite_at, painted_quads};
    let fx = fixture(cx);
    let source = "---\ntitle: Parity notes\ntags: [gpui, webview]\n---\n\
        Both shells.\n\n| Column | Value |\n| --- | --- |\n| alpha | 1 |\n";
    fs::write(fx.root.join("zz-m.md"), source).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "zz-m");
    let t = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
    let (quads, scale) = painted_quads(cx, fx.handle);
    let at = |x: f32, y: f32| composite_at(&quads, scale, gpui_kit::point(x, y));
    let doc = bounds(cx, &fx, "preview-document");
    let panel = bounds(cx, &fx, "preview-properties");
    // The surface: inside the document, below the panel's bottom margin.
    let surface = at(f32::from(doc.left()) + 4., f32::from(panel.bottom()) + 6.);
    let over = |top: explorer_gpui::domain::theme::Rgba, base: gpui_kit::Rgba| {
        let a = f32::from(top.3) / 255.;
        let ch = |t: u8, b: f32| f32::from(t) / 255. * a + b * (1. - a);
        gpui_kit::Rgba {
            r: ch(top.0, base.r),
            g: ch(top.1, base.g),
            b: ch(top.2, base.b),
            a: 1.,
        }
    };
    let near = |got: gpui_kit::Rgba, want: gpui_kit::Rgba, what: &str| {
        let d = [got.r - want.r, got.g - want.g, got.b - want.b]
            .iter()
            .map(|v| (v * 255.).abs())
            .fold(0., f32::max);
        assert!(d <= 1.0, "{what}: {got:?} vs {want:?} ({d} levels off)");
    };
    let card = over(t.hover, surface);
    near(
        at(f32::from(panel.right()) - 6., f32::from(panel.center().y)),
        card,
        "the card tints the preview surface",
    );
    let header = with_window(cx, &fx, |w, _| w.find(("md-cell", 0usize)).bounds());
    near(
        at(f32::from(header.left()) + 3., f32::from(header.top()) + 3.),
        card,
        "a header cell tints the preview surface",
    );
    let pill = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|x| x.text() == "webview")
            .map(|x| x.bounds())
    })
    .expect("the tag pill's text");
    near(
        at(f32::from(pill.left()) - 2., f32::from(pill.center().y)),
        over(t.pressed, card),
        "a tag pill tints the card",
    );
}

/// PIX-4(a), `preview-bottom-zoom150` of parity run 2026-12-14-125409: on
/// a 1x display (the cage's) the WebView's properties rows are 38.7, 42.7
/// and 39.7px at 150% (the later two with their 1px rule) and the card
/// 147px; GPUI's rows were 40, 44 and 41 and its card 152. A task item's
/// box is WebKit's 12px checkbox (16.8px at 140%: the capture's 17, not
/// 18), 2px after the item's start (the UA's margin), and its text starts
/// after the box's 6px margin and the space `marked` writes after the
/// `<input>`: the WebView's text sat 3-4px right of GPUI's. Headless WPE
/// WebKit, the Svelte CSS and the embedded Inter (pix4b-notes).
#[gpui_kit::test]
fn markdown_properties_and_task_items_sit_where_webkit_puts_them_on_a_1x_display(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    let source = "---\ntitle: Parity notes\ntags: [gpui, webview]\nstatus: draft\n---\n\
        - [x] Details, List and Tiles\n- [ ] Folder Peek\n";
    fs::write(fx.root.join("zz-m.md"), source).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    cx.simulate_window_scale_factor_change(fx.handle, 1.0);
    show_preview(cx, &fx);
    select(cx, &fx, "zz-m");
    // WPE at 100 / 140 / 150%: rows (incl. rules), card; box left after
    // the item's start, box size, text left after the box.
    for (zoom, rows, card, box_x, box_w, text_x) in [
        (100f32, [25.797, 28.797, 26.797], 99.391, 2., 12., 9.),
        (
            140.,
            [36.078, 39.859, 37.078],
            137.391,
            2.797,
            16.797,
            12.406,
        ),
        (150., [38.688, 42.688, 39.688], 147.063, 3., 18., 14.),
    ] {
        update_settings(cx, &fx, |s| s.zoom_level = f64::from(zoom));
        let at = format!("{zoom}%");
        let got: Vec<f32> = (0..3usize)
            .map(|i| {
                f32::from(
                    with_window(cx, &fx, |w, _| w.find(("preview-property", i)).bounds())
                        .size
                        .height,
                )
            })
            .collect();
        for (i, (g, w)) in got.iter().zip(rows).enumerate() {
            assert!((g - w).abs() <= 0.7, "{at}: row {i} {g}px, WebKit's {w}");
        }
        let panel = f32::from(bounds(cx, &fx, "preview-properties").size.height);
        assert!(
            (panel - card).abs() <= 1.0,
            "{at}: card {panel}px, WebKit's {card}"
        );
        let z = zoom / 100.;
        let item = with_window(cx, &fx, |w, _| w.find(("md-task-item", 0usize)).bounds());
        let boxed = with_window(cx, &fx, |w, _| w.find(("md-task-box", 0usize)).bounds());
        let text = with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|x| x.text().starts_with("Details"))
                .map(|x| x.bounds())
        })
        .expect("the task's text");
        let start = f32::from(item.left()) + 22. * z;
        let left = f32::from(boxed.left()) - start;
        assert!(
            (left - box_x).abs() <= 0.6,
            "{at}: box {left}px after the item's start, WebKit's {box_x}"
        );
        let width = f32::from(boxed.size.width);
        assert!(
            (width - box_w).abs() <= 0.6,
            "{at}: box {width}px wide, WebKit's {box_w}"
        );
        // WPE's gap is 6px and Inter's 0.28em space ([`text_x`]); the test
        // text system has its own space, so the gap is checked as 6px and
        // a space in it.
        let space = with_window(cx, &fx, |w, _| {
            let ts = w.text_system();
            let id = ts.resolve_font(&gpui_kit::font(ui::theme::UI_FONT));
            f32::from(ts.advance(id, px(12. * z), ' ').unwrap().width)
        });
        let inter = 12. * z * 0.28125;
        assert!(
            (6. * z + inter - text_x).abs() <= 0.8,
            "{at}: WPE's gap is the margin and a space"
        );
        let gap = f32::from(text.left() - boxed.right());
        assert!(
            (gap - (6. * z + space)).abs() <= 0.6,
            "{at}: text {gap}px after the box, not the margin {} and a space {space}",
            6. * z
        );
    }
}

/// PIX-4(d), `preview-code` of parity run 2026-12-14-125409: the WebView
/// prints `->` as two characters in Cascadia Code, where GPUI shaped the
/// arrow ligature. Code and plain text, and a Markdown code block, are
/// laid out with standard and contextual ligatures off. The test text
/// system shapes no ligature, so the painted text's features are the
/// contract.
#[gpui_kit::test]
fn code_text_is_shaped_without_ligatures(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("zz-arrow.rs"), "fn f() -> u8 { 1 }\n").unwrap();
    fs::write(
        fx.root.join("zz-block.md"),
        "```rust\nfn g() -> u8 { 2 }\n```\n",
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    for (file, line) in [
        ("zz-a", "fn f() -> u8 { 1 }"),
        ("zz-b", "fn g() -> u8 { 2 }"),
    ] {
        select(cx, &fx, file);
        let features = with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|x| x.text() == line)
                .map(|x| x.font_features().tag_value_list().to_vec())
        })
        .unwrap_or_else(|| panic!("{file}: {line:?} drawn"));
        for tag in ["liga", "calt"] {
            assert!(
                features.iter().any(|(t, v)| t == tag && *v == 0),
                "{file}: {tag} is not off: {features:?}"
            );
        }
    }
}

/// PIX-4(d): `pre.preview-text { white-space: pre-wrap; word-break:
/// break-all }` (`PreviewTextDocument.svelte`): a long text line fills each
/// row to the pane's width and breaks inside the word, so `ab ` followed by
/// a run of `x` that fits two rows only with the `ab ` takes two rows, where
/// word wrapping would put `ab ` alone on the first and need three.
#[gpui_kit::test]
fn a_long_text_line_breaks_inside_its_words_as_break_all_does(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // Line `k` is `k` glyphs: the first that takes two rows tells the
    // columns a row holds.
    let probe: String = (1..=200).map(|k| "m".repeat(k) + "\n").collect();
    fs::write(fx.root.join("zz-probe.txt"), probe).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "zz-p");
    let heights: Vec<f32> = with_window(cx, &fx, |w, _| {
        (0..200usize)
            .map(|i| f32::from(w.find(("preview-line", i)).bounds().size.height))
            .collect()
    });
    let line_h = heights[0];
    let cols = heights
        .iter()
        .position(|h| *h > line_h * 1.5)
        .expect("some probe line wraps");
    assert!(cols > 8, "a usable pane: {cols} columns");
    let line = format!("ab {}", "x".repeat(2 * cols - 3));
    fs::write(fx.root.join("zz-wrap.txt"), format!("{line}\n")).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    select(cx, &fx, "zz-w");
    let height = with_window(cx, &fx, |w, _| {
        f32::from(w.find(("preview-line", 0usize)).bounds().size.height)
    });
    assert_eq!(
        (height / line_h).round(),
        2.,
        "{line:?} in {cols} columns takes two rows, not three (height {height:?}, line {line_h:?})"
    );
}

/// `.preview-info` docked right: 11px rows with 8px/16px padding, a
/// divider under each but the last (a 34px pitch), spanning the pane, with
/// labels at the left and values flush right.
#[gpui_kit::test]
fn preview_info_rows_span_the_pane_at_the_webview_pitch(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "pic1");
    let pane = bounds(cx, &fx, "preview-pane");
    let info = bounds(cx, &fx, "preview-info");
    let rows: Vec<_> = ["Size", "Pixels", "Modified"]
        .into_iter()
        .map(|label| {
            let id = gpui_kit::SharedString::from(format!("preview-info-{label}"));
            with_window(cx, &fx, |w, _| w.find(id).bounds())
        })
        .collect();
    for row in &rows {
        assert_eq!(row.left(), info.left(), "rows span the info section");
        assert_eq!(row.right(), info.right());
        assert!(info.right() <= pane.right() && info.left() >= pane.left());
    }
    // 11px x 1.5 + 16px padding + the 1px divider.
    for pair in rows.windows(2) {
        let pitch = pair[1].top() - pair[0].top();
        assert!((f32::from(pitch) - 33.5).abs() <= 0.5, "pitch {pitch:?}");
    }
    assert!(
        (f32::from(rows[2].size.height) - 32.5).abs() <= 0.5,
        "the last row has no divider: {:?}",
        rows[2]
    );
    assert_eq!(info.bottom(), rows[2].bottom(), "pinned to the bottom");
    let value = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.visible() && t.text() == "1500 \u{d7} 1000")
            .map(|t| t.bounds())
    })
    .expect("pixel size shown");
    assert!(
        (value.right() - (rows[1].right() - px(16.))).abs() <= px(1.),
        "values sit flush right inside the 16px inset: {value:?}"
    );
}

fn texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible())
            .map(|t| t.text().to_string())
            .collect()
    })
}

fn shown_id(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) -> bool {
    with_window(cx, fx, |w, _| w.try_find(id).is_some())
}

#[gpui_kit::test]
fn long_code_is_cut_at_200_lines_with_a_note(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "lo");
    match content(cx, &fx) {
        PreviewContent::Code { text, .. } => assert_eq!(text.lines().count(), 200),
        other => panic!("{other:?}"),
    }
    assert!(labelled(cx, &fx, "Showing first 200 of 301 lines"));
    assert!(labelled(cx, &fx, "Rust Source File"));
}

/// `.preview-text`: `white-space: pre-wrap` and `word-break: break-all`.
/// Every line stays inside the document's 16px padding, and a long one takes
/// several. Code is coloured, and not wrapped (#2572, below).
#[gpui_kit::test]
fn text_wraps_inside_the_preview_and_code_is_highlighted(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let long = format!(
        "fn tally(words: &[&str]) -> usize {{ {} }}",
        "the quick brown fox jumps over the lazy dog ".repeat(8)
    );
    fs::write(fx.root.join("wide.rs"), format!("// tally\n{long}\n")).unwrap();
    fs::write(fx.root.join("wider.txt"), format!("{}\n", "x".repeat(600))).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "wider");
    let doc = bounds(cx, &fx, "preview-text");
    let texts = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible())
            .map(|t| (t.text().to_string(), t.bounds()))
            .collect::<Vec<_>>()
    });
    let (_, line) = texts
        .iter()
        .find(|(t, _)| *t == "x".repeat(600))
        .unwrap_or_else(|| panic!("the long line is drawn"));
    assert!(
        line.left() >= doc.left() + px(15.5) && line.right() <= doc.right() - px(15.5),
        "wrapped inside the 16px padding: {line:?} in {doc:?}"
    );
    assert!(
        line.size.height > px(2. * 12. * 1.6 - 0.5),
        "the long line wraps onto several lines: {line:?}"
    );
    select(cx, &fx, "wide");
    match content(cx, &fx) {
        PreviewContent::Code {
            language, tokens, ..
        } => {
            assert_eq!(language, "rust");
            let tokens = tokens.expect("highlighted");
            let kinds: Vec<_> = tokens[1].iter().map(|(_, k)| *k).collect();
            use explorer_gpui::domain::syntax::TokenKind;
            assert!(
                kinds.contains(&TokenKind::Keyword) && kinds.contains(&TokenKind::Title),
                "`fn tally` is a keyword and a title: {kinds:?}"
            );
            assert_eq!(tokens[0][0].1, TokenKind::Comment);
        }
        other => panic!("{other:?}"),
    }
}

#[gpui_kit::test]
fn csv_shows_a_table_and_malformed_csv_stays_text(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "da");
    match content(cx, &fx) {
        PreviewContent::Csv { table } => {
            assert_eq!(table.header, ["name", "age"]);
            assert_eq!(table.rows[1], ["Lovelace, A", "37"]);
        }
        other => panic!("{other:?}"),
    }
    assert!(shown(cx, &fx, "preview-csv"));
    select(cx, &fx, "ba");
    assert!(
        matches!(content(cx, &fx), PreviewContent::Text { text, .. } if text == "a,b\n1,2,3\n")
    );
}

/// `PreviewCsvTable.svelte` as the parity report compared it: no row
/// stripes, the preview font (12px, 16px lines, `6px 10px` padding, 28px
/// rows), a header row on the solid background over a divider, and one
/// column width (`csvColumnTemplate`: 8px a character plus 20, at least
/// 128) shared by the header and every row.
#[gpui_kit::test]
fn csv_rows_are_plain_28px_lines_under_a_solid_header(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "da");
    let header = bounds(cx, &fx, "csv-header");
    let rows: Vec<_> = (0..2usize)
        .map(|i| with_window(cx, &fx, |w, _| w.find(("csv-row", i)).bounds()))
        .collect();
    assert!((header.size.height - px(28.)).abs() < px(0.5), "{header:?}");
    for r in &rows {
        assert!((r.size.height - px(28.)).abs() < px(0.5), "{r:?}");
        assert_eq!(r.left(), header.left());
        assert_eq!(
            r.size.width, header.size.width,
            "rows share the header's columns"
        );
    }
    assert_eq!(rows[0].top(), header.bottom());
    assert_eq!(rows[1].top(), rows[0].bottom());
    // 'Lovelace, A' is the longest name: 11 x 8 + 20 = 108, so 128.
    let name = with_window(cx, &fx, |w, _| {
        w.within(gpui_kit::ElementId::from(("csv-row", 0usize)))
            .find(("csv-cell", 0usize))
            .bounds()
    });
    assert!((name.size.width - px(128.)).abs() < px(0.5), "{name:?}");
    // No stripes: both data rows paint the same (no fill of their own).
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let fill_at = |b: gpui_kit::Bounds<gpui_kit::Pixels>| {
        let p = gpui_kit::point(f32::from(b.left()) + 3., f32::from(b.center().y));
        quads
            .iter()
            .rev()
            .filter_map(|q| common::paint::paint_at(q, scale, p))
            .next()
    };
    assert_eq!(fill_at(rows[0]), fill_at(rows[1]), "no stripes");
    let t = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
    match fill_at(header) {
        Some(common::paint::Paint::Solid(c)) => assert!(
            common::paint::same(c, explorer_gpui::ui::theme::hsla(t.background)),
            "the header is on the solid background: {c:?}"
        ),
        other => panic!("header fill {other:?}"),
    }
}

/// PIX-4(e), `preview-csv` of parity run 2026-12-14-125409: `.preview-csv
/// { overflow-x: auto }` draws a horizontal bar under a table wider than
/// the pane, in an 8px gutter the table ends above. GPUI drew none, and
/// its rows ran on under where the bar sits. A table that fits keeps its
/// rows to the bottom and no bar.
#[gpui_kit::test]
fn a_wide_csv_ends_above_its_horizontal_bar(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let header: Vec<String> = (0..12).map(|c| format!("column-{c}")).collect();
    let line: Vec<String> = (0..12).map(|c| format!("value {c}")).collect();
    let body = std::iter::once(header.join(","))
        .chain(std::iter::repeat_n(line.join(","), 60))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(fx.root.join("zz-wide.csv"), body).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    let thumb = |cx: &mut TestAppContext| {
        let bar = with_window(cx, &fx, |w, _| w.try_find("csv-hbar").map(|e| e.bounds()))?;
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        quads
            .iter()
            .map(|q| common::paint::f32_bounds_scaled(q.bounds, scale))
            .find(|b| {
                b.size.height > 1.4
                    && b.size.height < 6.6
                    && b.size.width > 20.
                    && b.origin.y >= f32::from(bar.top()) - 0.5
                    && b.origin.y + b.size.height <= f32::from(bar.bottom()) + 0.5
            })
    };
    for (file, wide) in [("zz-w", true), ("da", false)] {
        select(cx, &fx, file);
        let csv = bounds(cx, &fx, "preview-csv");
        let rows = bounds(cx, &fx, "csv-rows");
        let gap = f32::from(csv.bottom() - rows.bottom());
        if wide {
            assert!(
                thumb(cx).is_some(),
                "{file}: a horizontal thumb under the table"
            );
            assert!(
                (gap - 8.).abs() <= 0.5,
                "{file}: the rows end 8px above the scroller's bottom: {gap}"
            );
        } else {
            assert!(thumb(cx).is_none(), "{file}: no bar when the table fits");
            assert!(gap.abs() <= 0.5, "{file}: rows to the bottom: {gap}");
        }
    }
}

/// `.preview-image-container`: the picture sits on a 6px checkerboard of
/// 3% white squares over the whole media area (transparency shows), where
/// GPUI drew a flat fill (parity report). Alternate squares are painted,
/// their neighbours not.
#[gpui_kit::test]
fn an_image_preview_sits_on_a_checkerboard(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "pic1");
    let area = bounds(cx, &fx, "preview-checker");
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let white = gpui_kit::Rgba {
        r: 1.,
        g: 1.,
        b: 1.,
        a: 0.03,
    }
    .into();
    let checker_at = |x: f32, y: f32| {
        quads.iter().any(|q| {
            matches!(
                common::paint::paint_at(q, scale, gpui_kit::point(x, y)),
                Some(common::paint::Paint::Solid(c)) if common::paint::same(c, white)
            )
        })
    };
    // The 12px tile centred in the area: its top-right quarter is filled,
    // its top-left is not (sampled near the area's top-left corner, in the
    // padding, clear of the picture).
    let squares = explorer_gpui::domain::preview::checker_squares(
        f32::from(area.size.width),
        f32::from(area.size.height),
        1.0,
    );
    assert!(!squares.is_empty());
    let [x, y, _, _] = squares
        .iter()
        .copied()
        .find(|s| s[0] >= 0. && s[1] >= 0.)
        .unwrap();
    let (ox, oy) = (f32::from(area.left()), f32::from(area.top()));
    assert!(checker_at(ox + x + 3., oy + y + 3.), "a filled square");
    let neighbour = if x >= 6. { x - 3. } else { x + 9. };
    assert!(
        !checker_at(ox + neighbour, oy + y + 3.),
        "its neighbour is not"
    );
}

/// #2670: a file without an extension shows its text, and a binary one says
/// there is nothing to show.
#[gpui_kit::test]
fn files_without_an_extension_show_their_text(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    fs::write(fx.root.join("zplain"), "first line\n").unwrap();
    fs::write(fx.root.join("zzbinary"), b"\x7fELF\0\0\0").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    select(cx, &fx, "zp");
    assert!(matches!(
        content(cx, &fx),
        PreviewContent::Text { text, .. } if text.contains("first line")
    ));
    cx.executor().advance_clock(Duration::from_secs(2));
    select(cx, &fx, "zzb");
    assert_eq!(content(cx, &fx), PreviewContent::Unsupported);
}

/// #2703: why a file has no preview wraps inside a narrow pane, in its
/// middle, instead of running off it.
#[gpui_kit::test]
fn a_preview_error_wraps_inside_the_pane(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |s| {
        s.settings.preview_pane_position = "right".into();
        s.settings.preview_pane_width = 200.;
    });
    show_preview(cx, &fx);
    fs::write(fx.root.join("zz.txt"), [0xffu8, 0xfe]).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    select(cx, &fx, "zz");
    let pane = bounds(cx, &fx, "preview-error");
    let text = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.visible() && t.text().starts_with("File contains invalid UTF-8"))
            .map(|t| t.bounds())
    })
    .expect("the reason is drawn");
    assert!(text.left() >= pane.left() && text.right() <= pane.right());
    assert!(
        text.size.height > px(30.),
        "on more than one line: {text:?}"
    );
    let off = text.center().x - pane.center().x;
    assert!(off.abs() < px(2.), "in the middle: {text:?} in {pane:?}");
}

#[gpui_kit::test]
fn binary_and_unsupported_files_say_so(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "bl");
    assert_eq!(content(cx, &fx), PreviewContent::Unsupported);
    assert!(labelled(cx, &fx, "No preview available"));
    fs::write(fx.root.join("zz.txt"), [0xffu8, 0xfe]).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    select(cx, &fx, "zz");
    assert!(labelled(
        cx,
        &fx,
        "File contains invalid UTF-8 (likely binary)"
    ));
}

#[gpui_kit::test]
fn folders_and_zips_list_children_under_a_collapsed_root(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "do");
    match content(cx, &fx) {
        PreviewContent::Folder {
            children,
            collapsed_root,
            ..
        } => {
            assert_eq!(collapsed_root.as_deref(), Some("inner"));
            assert_eq!(
                children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
                ["a.txt", "b.txt"]
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(labelled(cx, &fx, "inner/ single subfolder"));
    assert!(labelled(cx, &fx, "File folder"));
    assert_eq!(
        info(cx, &fx)
            .into_iter()
            .map(|(l, _)| l)
            .collect::<Vec<_>>(),
        ["Modified"],
        "folders have no Size row"
    );
    select(cx, &fx, "bu");
    match content(cx, &fx) {
        PreviewContent::Folder {
            children,
            collapsed_root,
            ..
        } => {
            assert_eq!(collapsed_root.as_deref(), Some("pkg"));
            assert_eq!(
                children
                    .iter()
                    .map(|c| (c.name.as_str(), c.is_dir))
                    .collect::<Vec<_>>(),
                [("src", true), ("readme.txt", false)]
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(labelled(cx, &fx, "pkg/ single top-level folder"));
    select(cx, &fx, "em");
    assert!(labelled(cx, &fx, "No preview available"), "an empty folder");
}

/// #2311: a folder's preview skips its lone subfolder, whose changes leave
/// the folder's own row alone: the preview follows them all the same.
#[gpui_kit::test]
fn a_folder_preview_follows_changes_in_the_subfolder_it_skipped(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "do");
    let docs = fx.root.join("docs");
    let inner = docs.join("inner");
    let listed = |cx: &mut TestAppContext| match content(cx, &fx) {
        PreviewContent::Folder {
            children,
            collapsed_root,
            ..
        } => (
            children.into_iter().map(|c| c.name).collect::<Vec<_>>(),
            collapsed_root,
        ),
        other => panic!("{other:?}"),
    };
    let changed = |cx: &mut TestAppContext, dir: &std::path::Path| {
        assert_eq!(fx.watcher.changed(dir), 1, "{dir:?} is watched");
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(200));
        settle(cx, &fx);
    };
    let owned = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();

    fs::remove_file(inner.join("a.txt")).unwrap();
    changed(cx, &inner);
    assert_eq!(listed(cx), (owned(&["b.txt"]), Some("inner".into())));

    fs::rename(&inner, docs.join("renamed")).unwrap();
    changed(cx, &docs);
    assert_eq!(listed(cx), (owned(&["b.txt"]), Some("renamed".into())));
    assert_eq!(fx.watcher.live(&inner), 0, "the old name is let go");

    fs::write(docs.join("beside.txt"), "").unwrap();
    changed(cx, &docs);
    assert_eq!(
        listed(cx),
        (owned(&["renamed", "beside.txt"]), None),
        "no longer a lone subfolder"
    );
    assert_eq!(fx.watcher.live(&docs.join("renamed")), 0);

    fs::remove_file(docs.join("beside.txt")).unwrap();
    fs::remove_dir_all(docs.join("renamed")).unwrap();
    changed(cx, &docs);
    assert!(labelled(cx, &fx, "No preview available"), "empty now");

    select(cx, &fx, "no");
    assert_eq!(fx.watcher.live(&docs), 0, "another file is shown");
}

/// #1040 (`3ebfba579`, `folder-preview-virtualization.spec.ts`): previewing
/// a 5000-entry folder draws only the child rows in view, the first children
/// show at once, and scrolling to the end reaches the last entry with the
/// drawn slice still small.
#[gpui_kit::test]
fn a_huge_folders_preview_draws_only_the_rows_in_view(cx: &mut TestAppContext) {
    const CHILDREN: usize = 5000;
    let fx = fixture(cx);
    let huge = fx.root.join("zz-huge");
    fs::create_dir(&huge).unwrap();
    for i in 0..CHILDREN {
        fs::write(huge.join(format!("child{i:04}.txt")), "").unwrap();
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "zz");
    match content(cx, &fx) {
        PreviewContent::Folder { children, .. } => assert_eq!(children.len(), CHILDREN),
        other => panic!("{other:?}"),
    }
    let drawn = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, cx| {
            w.render_frame(cx);
            (0..CHILDREN)
                .filter(|i| w.try_find(("preview-folder-row", *i)).is_some())
                .collect::<Vec<_>>()
        })
    };
    let first = drawn(cx);
    assert!(
        !first.is_empty() && first.len() < 200,
        "{} child rows drawn",
        first.len()
    );
    assert_eq!(first[0], 0, "the first children show at once");

    // Every child stays reachable: scrolled to the end, the last entry is
    // drawn and the slice is still small.
    let at = with_window(cx, &fx, |w, _| w.find("preview-content").bounds().center());
    input(cx, &fx, scroll(at, -10_000_000., Default::default()));
    let last = drawn(cx);
    assert!(
        last.contains(&(CHILDREN - 1)) && last.len() < 200,
        "scrolled to the end: {} rows from {:?}",
        last.len(),
        last.first()
    );
}

/// PS-23 (`PreviewFolderList.svelte` over `VirtualList`'s `overflow-y:
/// auto`): an overflowing folder preview draws the thin bar at its right
/// edge and its rows stop short of the bar's 8px gutter; a folder that
/// fits has neither.
#[gpui_kit::test]
fn a_long_folder_preview_carries_the_thin_bar_in_its_gutter(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for (dir, n) in [("zz-long", 200), ("zz-short", 2)] {
        let dir = fx.root.join(dir);
        fs::create_dir(&dir).unwrap();
        for i in 0..n {
            fs::write(dir.join(format!("child{i:03}.txt")), "").unwrap();
        }
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    let shot = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, cx| {
            w.render_frame(cx);
            let strip = w
                .try_find("preview-folder-vbar")
                .and_then(|_| w.within("preview-folder-vbar").try_find("scrollbar-strip"))
                .map(|e| e.bounds());
            let row = w.find(("preview-folder-row", 0usize)).bounds();
            (strip, row)
        })
    };
    select(cx, &fx, "zz-l");
    let (strip, row) = shot(cx);
    let strip = strip.expect("the bar's strip shows");
    assert_eq!(strip.size.width, px(8.), "{strip:?}");
    let list = with_window(cx, &fx, |w, _| w.find("preview-content").bounds());
    assert_eq!(
        row.right(),
        strip.left(),
        "rows stop at the gutter: {row:?} {strip:?} {list:?}"
    );
    select(cx, &fx, "zz-s");
    let (strip, row) = shot(cx);
    assert_eq!(strip, None, "a folder that fits has no bar");
    assert!(row.right() > row.left() + px(100.), "{row:?}");
}

#[gpui_kit::test]
fn an_edited_file_reloads_after_the_folder_refreshes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "no");
    fs::write(fx.root.join("notes.txt"), "changed on disk!").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(
        content(cx, &fx),
        PreviewContent::Text {
            text: "changed on disk!".into(),
            truncated: None
        }
    );
}

// ── Fullscreen ────────────────────────────────────────────────────────────

#[gpui_kit::test]
fn clicking_an_image_goes_fullscreen_where_arrows_step_files(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "pic1");
    let docked = bounds(cx, &fx, "preview-dock");
    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    let full = bounds(cx, &fx, "preview-pane");
    assert_eq!(full.size, size(px(1200.), px(800.)), "covers the window");
    assert_eq!(
        bounds(cx, &fx, "preview-dock"),
        docked,
        "the dock keeps its slot, so the panes keep their size"
    );

    keys(cx, &fx, "right");
    assert_eq!(selected_name(cx, &fx), ["pic2.png"]);
    // The info rows are hidden fullscreen; the preview shows pic2's.
    assert!(info(cx, &fx).contains(&("Pixels".into(), "4 \u{d7} 5".into())));
    keys(cx, &fx, "right");
    assert_eq!(
        selected_name(cx, &fx),
        ["readme.md"],
        "files only, in order"
    );
    keys(cx, &fx, "left");
    keys(cx, &fx, "left");
    assert_eq!(selected_name(cx, &fx), ["pic1.png"]);

    keys(cx, &fx, "escape");
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()));
    assert_eq!(
        selected_name(cx, &fx),
        ["pic1.png"],
        "Escape left the selection alone"
    );
    keys(cx, &fx, "down");
    assert_eq!(
        selected_name(cx, &fx),
        ["pic2.png"],
        "keys belong to the file list again"
    );
}

/// A left click at `at`.
fn press_at(cx: &mut TestAppContext, fx: &Fixture, at: Point<gpui_kit::Pixels>) {
    for event in [mouse_down(at), mouse_up(at)] {
        with_window(cx, fx, |w, cx| w.dispatch_event(event, cx));
    }
    settle(cx, fx);
}

/// #2435: Ctrl+Enter shows the selected file in a large card, with the
/// preview pane hidden or not. The keyboard scrolls it, a press beside it or
/// Escape closes it, and the list has the keyboard again.
#[gpui_kit::test]
fn ctrl_enter_opens_a_large_preview_over_the_window(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let line = "a line as wide as the window ".repeat(8) + "\n";
    fs::write(fx.root.join("report.txt"), line.repeat(500)).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    let open = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, _| w.try_find("preview-card").is_some())
            .unwrap()
    };
    for docked in [false, true] {
        if docked {
            show_preview(cx, &fx);
        }
        select(cx, &fx, "rep");
        for close in ["escape", "a press beside it"] {
            keys(cx, &fx, "ctrl-enter");
            assert!(open(cx) && preview(cx, &fx, |p| p.is_modal()), "{docked}");
            let card = bounds(cx, &fx, "preview-card");
            assert!(card.size.width > px(900.) && card.size.width < px(1200.));
            assert!(card.size.height > px(600.) && card.size.height < px(800.));
            let content = bounds(cx, &fx, "preview-pane");
            assert!(card.contains(&content.origin) && card.contains(&content.bottom_right()));
            let scrolled = |cx: &mut TestAppContext| preview(cx, &fx, |p| p.text_scroll_offset().y);
            let before = scrolled(cx);
            keys(cx, &fx, "down");
            assert!(scrolled(cx) < before, "{docked}: the keyboard scrolls it");
            assert_eq!(selected_name(cx, &fx), ["report.txt"]);
            match close {
                "escape" => keys(cx, &fx, "escape"),
                _ => {
                    press_at(cx, &fx, point(px(20.), px(400.)));
                }
            }
            assert!(!open(cx), "{docked}: {close}");
            assert!(!preview(cx, &fx, |p| p.is_modal() || p.is_fullscreen()));
            let kept = preview(cx, &fx, |p| p.subject().is_some());
            assert_eq!(kept, docked, "a hidden preview reads nothing");
        }
    }
    keys(cx, &fx, "up");
    assert_ne!(selected_name(cx, &fx), ["report.txt"], "the list's keys");
}

/// #2504: the large card is not seen until its picture is there, at the
/// picture's size; Escape works meanwhile, and stepping on keeps the card.
#[gpui_kit::test]
fn the_large_preview_opens_with_its_picture_in_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for name in ["wall1.png", "wall2.png"] {
        image::RgbImage::from_pixel(800, 400, image::Rgb([30, 120, 200]))
            .save(fx.root.join(name))
            .unwrap();
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    let held = HeldLoads::install(cx);
    select(cx, &fx, "wall1");
    // The card a frame shows: none while it waits for its picture.
    let shown = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            let waits = w.try_find("preview-card-wait").is_some();
            let card = w.try_find("preview-card").map(|c| c.bounds().size);
            card.filter(|_| !waits)
        })
        .unwrap()
    };

    held.hold(true);
    cx.simulate_keystrokes(fx.handle, "ctrl-enter");
    assert!(preview(cx, &fx, |p| p.is_modal()));
    assert_eq!(shown(cx), None, "nothing to show yet");
    cx.simulate_keystrokes(fx.handle, "escape");
    assert!(!preview(cx, &fx, |p| p.is_modal()), "Escape closes it");

    cx.simulate_keystrokes(fx.handle, "ctrl-enter");
    assert_eq!(shown(cx), None);
    held.hold(false);
    held.release();
    // The first frame that shows the card has it at its final size, with the
    // picture decoded.
    let mut first = None;
    for _ in 0..500 {
        if !cx.executor().tick() {
            std::thread::sleep(Duration::from_millis(2));
        }
        first = shown(cx);
        if first.is_some() {
            break;
        }
    }
    let first = first.expect("the card shows");
    let source = preview(cx, &fx, |p| p.image_source().unwrap().to_string());
    let decoded = cx.update(|cx| AppState::get(cx).decoded.lock().unwrap().pixels(&source));
    assert_eq!(decoded, Some(800 * 400), "with its picture");
    settle(cx, &fx);
    assert_eq!(Some(first), shown(cx), "it does not change size");

    held.hold(true);
    cx.simulate_keystrokes(fx.handle, "right");
    assert!(shown(cx).is_some(), "the card stays while the next loads");
    held.hold(false);
    held.release();
    settle(cx, &fx);
}

/// #2479: the large card is as large as what it shows: a note or a small
/// picture gets a small one in the middle of the window, a long document or
/// a big picture the room there is, and zooming in makes it grow.
#[gpui_kit::test]
fn the_large_preview_is_as_large_as_its_content(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("report.txt"), "short\n".repeat(500)).unwrap();
    fs::write(fx.root.join("wide.txt"), "wide ".repeat(400)).unwrap();
    image::RgbaImage::new(600, 400)
        .save(fx.root.join("small.png"))
        .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    let card = |cx: &mut TestAppContext, name: &str| {
        select(cx, &fx, name);
        keys(cx, &fx, "ctrl-enter");
        settle(cx, &fx);
        let card = bounds(cx, &fx, "preview-card");
        let centre = card.center() - point(px(600.), px(400.));
        assert!(centre.x.abs() < px(1.) && centre.y.abs() < px(1.), "{name}");
        card.size
    };
    // The least size, under the row with the file's details.
    let least = |s: gpui_kit::Size<gpui_kit::Pixels>| s.width < px(520.) && s.height < px(420.);

    let note = card(cx, "notes");
    assert!(least(note), "a two-line note: {note:?}");
    let line = bounds(cx, &fx, "preview-text");
    assert!(bounds(cx, &fx, "preview-card").contains(&line.bottom_right()));
    keys(cx, &fx, "escape");

    let long = card(cx, "rep");
    assert!(long.width < px(520.) && long.height > px(680.), "{long:?}");
    keys(cx, &fx, "escape");
    let wide = card(cx, "wide");
    assert!(wide.width > px(1000.) && wide.height < px(520.), "{wide:?}");
    keys(cx, &fx, "escape");
    let page = card(cx, "read");
    assert!(page.width < px(1000.) && page.height < px(520.), "{page:?}");
    keys(cx, &fx, "escape");
    let folder = card(cx, "doc");
    assert!(least(folder), "{folder:?}");
    keys(cx, &fx, "escape");

    // The 600 x 400 picture is drawn at its own size, clear of the edges.
    let picture = card(cx, "small");
    let shown = bounds(cx, &fx, "preview-image");
    assert_eq!(shown.size, size(px(600.), px(400.)));
    assert!(picture.width > px(650.) && picture.width < px(760.));
    assert!(picture.height > px(520.) && picture.height < px(630.));
    keys(cx, &fx, "=");
    let zoomed = bounds(cx, &fx, "preview-card").size;
    assert!(zoomed.width > picture.width && zoomed.height > picture.height);
    let shown = bounds(cx, &fx, "preview-image");
    assert!((shown.size.width - px(750.)).abs() < px(1.), "{shown:?}");
    // A press beside it, well inside the window, closes it.
    press_at(cx, &fx, point(px(120.), px(400.)));
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()));

    let big = card(cx, "pic1");
    assert!(big.width > px(900.) && big.height > px(680.), "{big:?}");
}

/// Fullscreen images zoom and pan (#219, #236): +/- zoom about the
/// centre, 0 resets, arrows pan while zoomed instead of stepping files,
/// Ctrl+wheel zooms keeping the point under the cursor, a drag pans, and
/// neither a drag nor a click while zoomed leaves fullscreen.
#[gpui_kit::test]
fn a_fullscreen_image_zooms_and_pans(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "pic1");
    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    let fit = bounds(cx, &fx, "preview-image");
    let centre = fit.center();
    assert!(
        texts(cx, &fx).contains(&"100%".to_string()),
        "the zoom readout"
    );

    keys(cx, &fx, "=");
    assert!(texts(cx, &fx).contains(&"125%".to_string()));
    let zoomed = bounds(cx, &fx, "preview-image");
    assert!(
        (zoomed.size.width - fit.size.width * 1.25).abs() < px(0.5),
        "{fit:?} -> {zoomed:?}"
    );
    assert!(
        (zoomed.center().x - centre.x).abs() < px(0.5),
        "about the centre"
    );

    // Zoomed, Right pans the picture left instead of stepping files.
    keys(cx, &fx, "right");
    assert_eq!(selected_name(cx, &fx), ["pic1.png"]);
    let panned = bounds(cx, &fx, "preview-image");
    assert!(
        panned.origin.x < zoomed.origin.x,
        "{zoomed:?} -> {panned:?}"
    );

    keys(cx, &fx, "0");
    assert_eq!(bounds(cx, &fx, "preview-image"), fit, "reset to fit");

    // Ctrl+wheel up at a point right of centre: that image point stays put.
    let at = point(centre.x + px(100.), centre.y);
    let image_x =
        |b: Bounds<gpui_kit::Pixels>| f32::from(at.x - b.origin.x) / f32::from(b.size.width);
    let before = image_x(fit);
    input(cx, &fx, scroll(at, 30.0, gpui_kit::Modifiers::control()));
    let wheeled = bounds(cx, &fx, "preview-image");
    assert!(wheeled.size.width > fit.size.width, "zoomed in");
    assert!((image_x(wheeled) - before).abs() < 0.005, "cursor-anchored");

    // A drag pans; its release and a plain click while zoomed stay.
    let start = wheeled.center();
    input(cx, &fx, mouse_move(start, None));
    input(cx, &fx, mouse_down(start));
    assert_eq!(
        selected_name(cx, &fx),
        ["pic1.png"],
        "a press in fullscreen never reaches the list under it"
    );
    for step in 1..=4 {
        let p = point(
            start.x + px(10. * step as f32),
            start.y + px(5. * step as f32),
        );
        input(cx, &fx, mouse_move(p, Some(gpui_kit::MouseButton::Left)));
    }
    input(
        cx,
        &fx,
        mouse_up(point(start.x + px(40.), start.y + px(20.))),
    );
    let dragged = bounds(cx, &fx, "preview-image");
    assert!(
        (dragged.origin.x - wheeled.origin.x - px(40.)).abs() < px(0.5)
            && (dragged.origin.y - wheeled.origin.y - px(20.)).abs() < px(0.5),
        "{wheeled:?} -> {dragged:?}"
    );
    assert!(
        preview(cx, &fx, |p| p.is_fullscreen()),
        "a drag does not exit"
    );
    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    assert!(
        preview(cx, &fx, |p| p.is_fullscreen()),
        "nor does a zoomed click"
    );

    // Leaving fullscreen drops the zoom: the docked picture fits again.
    keys(cx, &fx, "escape");
    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    assert_eq!(bounds(cx, &fx, "preview-image"), fit);
}

/// A 2000×1500 (4:3) picture, larger than the docked pane's rendition
/// bucket, so the dock draws a rendition and fullscreen the original.
fn landscape(cx: &mut TestAppContext, fx: &Fixture) -> String {
    let path = fx.root.join("landscape.png");
    image::RgbImage::from_pixel(2000, 1500, image::Rgb([30, 120, 200]))
        .save(&path)
        .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, fx);
    show_preview(cx, fx);
    select(cx, fx, "la");
    assert_eq!(selected_name(cx, fx), ["landscape.png"]);
    s(&path)
}

/// Clicks `id` and returns `of`'s bounds in the frame that click drew,
/// before the harness draws any other: the real window draws no other
/// until something else changes.
fn click_then_bounds(
    cx: &mut TestAppContext,
    fx: &Fixture,
    id: &'static str,
    of: &'static str,
) -> Bounds<gpui_kit::Pixels> {
    with_window(cx, fx, |w, cx| {
        w.click(id, cx);
        w.find(of).bounds()
    })
}

/// The window the fixture opens.
const WINDOW: (f32, f32) = (1200., 800.);

/// `.preview-pane.fullscreen` covers the window from every dock (#592);
/// its header and info rows are hidden so the picture fills it
/// (`PreviewPane.svelte`), while the dock slot and the panes keep their
/// boxes (`fullscreen-preview-pane-width`). Leaving puts the dock back.
/// The frame each click draws is checked, not one forced afterwards: the
/// real window draws no other until something else changes.
#[gpui_kit::test]
fn fullscreen_covers_the_window_without_the_pane_chrome(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    landscape(cx, &fx);
    let window = size(px(WINDOW.0), px(WINDOW.1));
    for dock in [
        CommandId::PreviewPanePositionRight,
        CommandId::PreviewPanePositionBottom,
        CommandId::PreviewPanePositionTop,
    ] {
        run(cx, &fx, dock);
        assert!(shown(cx, &fx, "preview-info"), "{dock:?}: the info rows");
        assert!(shown(cx, &fx, "preview-filename"), "{dock:?}: the header");
        let docked = bounds(cx, &fx, "preview-pane");
        let slot = bounds(cx, &fx, "preview-dock");
        let panes = bounds(cx, &fx, "pane-column");

        with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
        assert!(preview(cx, &fx, |p| p.is_fullscreen()), "{dock:?}");
        for id in ["preview-overlay", "preview-pane"] {
            let b = bounds(cx, &fx, id);
            assert_eq!(
                (b.origin, b.size),
                (Point::default(), window),
                "{dock:?}: {id}"
            );
        }
        assert!(!shown(cx, &fx, "preview-info"), "{dock:?}: no info rows");
        assert!(!shown(cx, &fx, "preview-filename"), "{dock:?}: no header");
        assert!(
            !texts(cx, &fx).iter().any(|t| t == "2000 \u{d7} 1500"),
            "{dock:?}: no pixel size over the picture"
        );
        assert_eq!(bounds(cx, &fx, "preview-dock"), slot, "{dock:?}: slot");
        assert_eq!(bounds(cx, &fx, "pane-column"), panes, "{dock:?}: panes");

        with_window(cx, &fx, |w, cx| w.click("preview-fullscreen-exit", cx));
        assert!(!preview(cx, &fx, |p| p.is_fullscreen()), "{dock:?}");
        assert_eq!(bounds(cx, &fx, "preview-pane"), docked, "{dock:?}: back");
        assert!(
            shown(cx, &fx, "preview-info"),
            "{dock:?}: docked again, the info rows"
        );
    }
}

/// Only the picture enters fullscreen (#1078): its box hugs the visible
/// picture, so a click on the area around it does nothing.
#[gpui_kit::test]
fn only_the_picture_enters_fullscreen(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    landscape(cx, &fx);
    let area = bounds(cx, &fx, "preview-image-area");
    let picture = bounds(cx, &fx, "preview-image");
    // A landscape picture in the tall right dock: space above it.
    assert!(
        picture.origin.y - area.origin.y > px(20.),
        "{picture:?} in {area:?}"
    );
    with_window(cx, &fx, |w, cx| {
        w.click_at("preview-image-area", point(px(10.), px(10.)), cx)
    });
    settle(cx, &fx);
    assert!(
        !preview(cx, &fx, |p| p.is_fullscreen()),
        "around the picture"
    );
    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()), "on the picture");
}

/// `300b5abc2` (#1039, `e2e/text-preview-fullscreen.spec.ts`): fullscreen
/// text, markdown and code zoom with the plain mouse wheel (up grows the
/// text, with a percentage pill like the image's), and the docked size is
/// kept (the app zoom is compensated).
#[gpui_kit::test]
fn a_fullscreen_text_preview_zooms_with_the_wheel(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "notes");
    with_window(cx, &fx, |w, cx| {
        fx.ws
            .read(cx)
            .preview()
            .clone()
            .update(cx, |p, cx| p.set_fullscreen(true, w, cx));
    });
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    let line = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.visible() && t.text() == "hello")
                .map(|t| t.bounds())
        })
        .expect("the first line is drawn")
    };
    let docked = line(cx);
    let at = point(px(600.), px(400.));
    input(cx, &fx, scroll(at, 30.0, gpui_kit::Modifiers::control()));
    let zoomed = line(cx);
    assert!(
        zoomed.size.height > docked.size.height * 1.05,
        "wheel up grows the text: {docked:?} -> {zoomed:?}"
    );
    assert!(
        texts(cx, &fx).iter().any(|t| t.ends_with('%')),
        "a zoom pill reads the percentage"
    );
    input(cx, &fx, scroll(at, -60.0, gpui_kit::Modifiers::control()));
    assert!(
        line(cx).size.height < zoomed.size.height,
        "wheel down shrinks it"
    );
}

/// Enters fullscreen on the file named `prefix`.
fn fullscreen_on(cx: &mut TestAppContext, fx: &Fixture, prefix: &str) {
    show_preview(cx, fx);
    select(cx, fx, prefix);
    with_window(cx, fx, |w, cx| {
        fx.ws
            .read(cx)
            .preview()
            .clone()
            .update(cx, |p, cx| p.set_fullscreen(true, w, cx));
    });
    settle(cx, fx);
    assert!(preview(cx, fx, |p| p.is_fullscreen()));
}

/// The visible text equal to `want`, if drawn.
fn text_box(cx: &mut TestAppContext, fx: &Fixture, want: &str) -> Option<Bounds<gpui_kit::Pixels>> {
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.visible() && t.text() == want)
            .map(|t| t.bounds())
    })
}

fn pill(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    texts(cx, fx).into_iter().find(|t| t.ends_with('%'))
}

/// Ctrl+wheel: the fullscreen zoom gesture (#2198).
fn wheel(cx: &mut TestAppContext, fx: &Fixture, dy: f32) {
    let at = point(px(600.), px(400.));
    input(cx, fx, scroll(at, dy, gpui_kit::Modifiers::control()));
}

/// Text, Markdown and code each zoom by one 15% notch and read it in the
/// pill, which says 100% before any wheel.
#[gpui_kit::test]
fn every_fullscreen_text_kind_zooms_and_reads_its_percentage(cx: &mut TestAppContext) {
    for (file, line) in [
        ("notes", "hello"),
        ("long", "fn x() {}"),
        ("readme", "Title"),
    ] {
        let fx = fixture(cx);
        fullscreen_on(cx, &fx, file);
        assert_eq!(pill(cx, &fx).as_deref(), Some("100%"), "{file}");
        let docked = text_box(cx, &fx, line).unwrap_or_else(|| panic!("{file}: {line} drawn"));
        wheel(cx, &fx, 30.0);
        assert_eq!(pill(cx, &fx).as_deref(), Some("115%"), "{file}");
        let zoomed = text_box(cx, &fx, line).expect(line);
        assert!(
            zoomed.size.height > docked.size.height * 1.05,
            "{file}: {docked:?} -> {zoomed:?}"
        );
        wheel(cx, &fx, -30.0);
        assert_eq!(pill(cx, &fx).as_deref(), Some("100%"), "{file}: wheel down");
        wheel(cx, &fx, -30.0);
        assert_eq!(
            pill(cx, &fx).as_deref(),
            Some("100%"),
            "{file}: never below 100%"
        );
        assert_eq!(
            text_box(cx, &fx, line),
            Some(docked),
            "{file}: the wheel zooms and does not scroll"
        );
    }
}

/// CSV and folders are excluded (`textZoomable`): no pill, and the wheel
/// changes nothing.
#[gpui_kit::test]
fn fullscreen_csv_and_folders_do_not_zoom_with_the_wheel(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fullscreen_on(cx, &fx, "data.csv");
    let row =
        |cx: &mut TestAppContext| with_window(cx, &fx, |w, _| w.find(("csv-row", 0usize)).bounds());
    let before = row(cx);
    wheel(cx, &fx, 30.0);
    assert_eq!(pill(cx, &fx), None, "csv shows no zoom pill");
    assert_eq!(row(cx), before, "csv rows keep their size");
    let fx = fixture(cx);
    fullscreen_on(cx, &fx, "docs");
    wheel(cx, &fx, 30.0);
    assert_eq!(pill(cx, &fx), None, "a folder shows no zoom pill");
}

/// #2198: the plain wheel scrolls fullscreen text natively and leaves its
/// zoom alone.
#[gpui_kit::test]
fn the_plain_wheel_scrolls_fullscreen_text_without_zooming(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fullscreen_on(cx, &fx, "long");
    let top = text_box(cx, &fx, "fn x() {}").expect("first line").origin.y;
    let at = point(px(600.), px(400.));
    input(cx, &fx, scroll(at, -60.0, gpui_kit::Modifiers::default()));
    let after = text_box(cx, &fx, "fn x() {}").map(|b| b.origin.y);
    assert_ne!(after, Some(top), "the wheel scrolled the text");
    assert_eq!(
        pill(cx, &fx).as_deref(),
        Some("100%"),
        "and did not zoom it"
    );
    wheel(cx, &fx, 30.0);
    assert_eq!(pill(cx, &fx).as_deref(), Some("115%"), "Ctrl+wheel zooms");
}

/// #2197: a folder or archive listing gains nothing from fullscreen, so the
/// pane's double click leaves it docked; a text file still enters it.
#[gpui_kit::test]
fn double_clicking_a_folder_or_archive_preview_stays_docked(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    for prefix in ["do", "bundle"] {
        select(cx, &fx, prefix);
        with_window(cx, &fx, |w, cx| w.double_click("preview-content", cx));
        settle(cx, &fx);
        assert!(
            !preview(cx, &fx, |p| p.is_fullscreen()),
            "{prefix}: a listing does not enter fullscreen"
        );
    }
}

/// Zoomed text keeps Left/Right stepping between files (they do not pan),
/// Down scrolls it, and the next file opens at 100% again.
#[gpui_kit::test]
fn zoomed_fullscreen_text_steps_with_arrows_scrolls_with_down_and_resets(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fullscreen_on(cx, &fx, "long");
    wheel(cx, &fx, 30.0);
    let top = text_box(cx, &fx, "fn x() {}").expect("first line").origin.y;
    keys(cx, &fx, "down");
    let after = text_box(cx, &fx, "fn x() {}").map(|b| b.origin.y);
    assert!(
        after.is_none_or(|y| y < top),
        "Down scrolls the text: {top:?} -> {after:?}"
    );
    assert_ne!(after, Some(top), "Down moved the text");
    assert_eq!(
        pill(cx, &fx).as_deref(),
        Some("115%"),
        "scrolling keeps the zoom"
    );
    let from = selected_name(cx, &fx);
    keys(cx, &fx, "right");
    assert_ne!(selected_name(cx, &fx), from, "Right steps to another file");
    assert!(preview(cx, &fx, |p| p.is_fullscreen()), "still fullscreen");
    assert_eq!(
        pill(cx, &fx).as_deref(),
        Some("100%"),
        "the next file opens at 100%"
    );
    keys(cx, &fx, "=");
    assert_eq!(
        pill(cx, &fx).as_deref(),
        Some("125%"),
        "+ zooms text by a key step"
    );
}

/// The scrollbar thumb inside the fullscreen text's bar (window pixels),
/// found as the narrow painted quad (2px at rest, 6px hovered) in the bar's strip.
fn text_thumb(cx: &mut TestAppContext, fx: &Fixture) -> Option<Bounds<gpui_kit::Pixels>> {
    let bar = bounds(cx, fx, "preview-text-vbar");
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    quads
        .iter()
        .map(|q| {
            let b = q.bounds;
            (
                b.origin.x.0 / scale,
                b.origin.y.0 / scale,
                b.size.width.0 / scale,
                b.size.height.0 / scale,
            )
        })
        .find(|&(x, y, w, h)| {
            w > 1.4
                && w < 6.6
                && x > f32::from(bar.right()) - 12.0
                && x >= f32::from(bar.left())
                && y >= f32::from(bar.top()) - 0.5
                && y + h <= f32::from(bar.bottom()) + 0.5
                && h < f32::from(bar.size.height)
        })
        .map(|(x, y, w, h)| Bounds::new(point(px(x), px(y)), gpui_kit::size(px(w), px(h))))
}

/// The WebView's fullscreen text keeps a draggable vertical scrollbar
/// (the wheel zooms): dragging its thumb scrolls the text, and zooming makes
/// the thumb shorter, the text being longer against the same view.
#[gpui_kit::test]
fn the_fullscreen_text_scrollbar_thumb_drags_the_text_and_tracks_zoom(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fullscreen_on(cx, &fx, "long");
    let thumb = text_thumb(cx, &fx).expect("a thumb for 300 lines");
    let grab = thumb.center();
    common::drag(cx, fx.handle, grab, point(grab.x, grab.y + px(60.)));
    settle(cx, &fx);
    // The thumb is drawn from the text's scroll offset: it followed the drag
    // (the lines are all alike, so the offset is read off the thumb).
    let after = text_thumb(cx, &fx).expect("thumb");
    assert!(
        after.top() > thumb.top() + px(50.),
        "the thumb followed: {thumb:?} -> {after:?}"
    );
    keys(cx, &fx, "down");
    assert!(
        text_thumb(cx, &fx).expect("thumb").top() > after.top(),
        "Down moves the same thumb"
    );
    wheel(cx, &fx, 30.0);
    wheel(cx, &fx, 30.0);
    let zoomed = text_thumb(cx, &fx).expect("thumb");
    let ratio = f32::from(zoomed.size.height) / f32::from(thumb.size.height);
    assert!(
        (ratio - 1.0 / 1.15f32.powi(2)).abs() < 0.05,
        "thumb shrinks with zoom: {thumb:?} -> {zoomed:?}"
    );
}

/// #2616: a click on the picture in the large card, or beside it, fills the
/// window with it; from there a click, Escape and the close button each go
/// back to the card, which the same Escape and button then close.
#[gpui_kit::test]
fn a_click_in_the_large_card_fills_the_window_and_the_way_back_is_the_card(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    landscape(cx, &fx);
    keys(cx, &fx, "ctrl-enter");
    settle(cx, &fx);
    let card = |cx: &mut TestAppContext| {
        assert!(preview(cx, &fx, |p| p.is_fullscreen()), "still open");
        shown(cx, &fx, "preview-card")
    };
    assert!(card(cx), "opens as a card");
    let small = bounds(cx, &fx, "preview-image");
    let beside = bounds(cx, &fx, "preview-checker").origin + point(px(4.), px(4.));
    assert!(!small.contains(&beside), "{small:?}");
    let exit = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, cx| w.click("preview-fullscreen-exit", cx));
        settle(cx, &fx);
    };
    for (at, back) in [
        (small.center(), "click"),
        (beside, "escape"),
        (small.center(), "button"),
    ] {
        press_at(cx, &fx, at);
        settle(cx, &fx);
        assert!(!card(cx), "{back}: fills the window");
        assert_eq!(
            bounds(cx, &fx, "preview-pane").size,
            size(px(1200.), px(800.))
        );
        assert!(bounds(cx, &fx, "preview-image").size.width > small.size.width);
        match back {
            "click" => press_at(cx, &fx, small.center()),
            "escape" => keys(cx, &fx, "escape"),
            _ => exit(cx),
        }
        settle(cx, &fx);
        assert!(card(cx), "{back}: back to the card");
        assert_eq!(bounds(cx, &fx, "preview-image"), small, "{back}: as it was");
    }

    // A double click is not there and back again.
    click_at(cx, &fx, small.center(), 1);
    click_at(cx, &fx, small.center(), 2);
    settle(cx, &fx);
    assert!(!card(cx), "a double click");
    // The shortcut that opened the card closes it from here too.
    keys(cx, &fx, "ctrl-enter");
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()), "closes");

    keys(cx, &fx, "ctrl-enter");
    settle(cx, &fx);
    assert!(card(cx), "opens as a card again");
    exit(cx);
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()), "closes");
}

/// #2619: the large card has the preview's info over its content, and Toggle
/// Preview Info shows and hides it there as in the pane.
#[gpui_kit::test]
fn the_preview_info_shows_in_the_large_card_too(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "no");
    keys(cx, &fx, "ctrl-enter");
    settle(cx, &fx);
    assert!(shown(cx, &fx, "preview-card"));
    let row = bounds(cx, &fx, "preview-info");
    let card = bounds(cx, &fx, "preview-card");
    let text = bounds(cx, &fx, "preview-text");
    assert!(labelled(cx, &fx, "Size: 11 bytes"));
    assert!(card.contains(&row.origin) && card.contains(&row.bottom_right()));
    assert!(row.bottom() <= text.top(), "{row:?} over {text:?}");
    let exit = bounds(cx, &fx, "preview-fullscreen-exit");
    assert!(row.right() <= exit.left(), "clear of the close button");

    run(cx, &fx, CommandId::TogglePreviewInfo);
    assert!(shown(cx, &fx, "preview-card"), "the card stays");
    assert!(!shown(cx, &fx, "preview-info"));
    assert!(bounds(cx, &fx, "preview-card").size.height <= card.size.height);
    keys(cx, &fx, "escape");
    show_preview(cx, &fx);
    assert!(!shown(cx, &fx, "preview-info"), "one switch for both");
    run(cx, &fx, CommandId::TogglePreviewInfo);
    assert!(shown(cx, &fx, "preview-info"));

    // A picture still fits the card, which the row makes no taller than the
    // window has room for.
    select(cx, &fx, "pic1");
    keys(cx, &fx, "ctrl-enter");
    settle(cx, &fx);
    let card = bounds(cx, &fx, "preview-card");
    let picture = bounds(cx, &fx, "preview-image");
    assert!(card.size.height < px(800.) && card.contains(&picture.bottom_right()));
    assert!(picture.size.height > px(400.), "{picture:?}");
    assert!(bounds(cx, &fx, "preview-info").bottom() <= picture.top());
    // The whole window is the picture's.
    press_at(cx, &fx, picture.center());
    settle(cx, &fx);
    assert!(!shown(cx, &fx, "preview-info"));
}

/// #2626: what a double click on a file does is a setting: open it, or show
/// it in the large preview. Folders open either way, and Enter opens files.
#[gpui_kit::test]
fn a_double_click_opens_a_file_or_previews_it_by_the_setting(cx: &mut TestAppContext) {
    let opened = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = opened.clone();
    let fx = fixture_with(cx, move |state| {
        state.launcher = Arc::new(move |p: &Path, _: Option<u32>| {
            log.lock().unwrap().push(p.display().to_string());
            Ok(())
        });
    });
    let entry = |name: &str| SharedString::from(format!("entry-{}", s(&fx.root.join(name))));
    let double = |cx: &mut TestAppContext, name: &str| {
        let at = with_window(cx, &fx, |w, _| w.find(entry(name)).bounds().center());
        click_at(cx, &fx, at, 1);
        click_at(cx, &fx, at, 2);
        settle(cx, &fx);
    };
    let count = || opened.lock().unwrap().len();
    double(cx, "notes.txt");
    assert_eq!(count(), 1, "opens by default");
    assert!(!shown(cx, &fx, "preview-card"));

    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        cx.update(|cx| AppState::update_settings(cx, |s| s.double_click_file = "preview".into()));
        double(cx, "notes.txt");
        assert_eq!(count(), 1, "{view:?}: not opened");
        assert!(shown(cx, &fx, "preview-card"), "{view:?}");
        assert_eq!(selected_name(cx, &fx), ["notes.txt"]);
        keys(cx, &fx, "escape");
        assert!(
            !shown(cx, &fx, "preview-card"),
            "{view:?}: Escape closes it"
        );
    }
    keys(cx, &fx, "enter");
    assert_eq!(count(), 2, "Enter opens it");
    let at = |cx: &mut TestAppContext| {
        fx.ws.read_with(cx, |ws, cx| {
            ws.active_pane().read(cx).state.path().to_string()
        })
    };
    let before = at(cx);
    run(cx, &fx, CommandId::ViewDetails);
    double(cx, "docs");
    assert_ne!(at(cx), before, "a folder opens");
}

/// #2593: the preview pane's full screen goes back to the pane at a click, on
/// the picture or beside it; not at a drag's release, nor while zoomed, nor
/// at the second click of the double one that opened it.
#[gpui_kit::test]
fn a_click_in_full_screen_goes_back_to_the_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    landscape(cx, &fx);
    let full = |cx: &mut TestAppContext| preview(cx, &fx, |p| p.is_fullscreen());
    let docked = bounds(cx, &fx, "preview-image").center();
    for beside in [false, true] {
        click_at(cx, &fx, docked, 1);
        click_at(cx, &fx, docked, 2);
        settle(cx, &fx);
        assert!(full(cx), "a double click ends in full screen");

        let area = bounds(cx, &fx, "preview-pane");
        let picture = bounds(cx, &fx, "preview-image");
        let at = match beside {
            true => area.origin + point(px(4.), px(4.)),
            false => picture.center(),
        };
        assert_eq!(picture.contains(&at), !beside);

        let drag = |cx: &mut TestAppContext| {
            let to = at + point(px(30.), px(10.));
            input(cx, &fx, mouse_move(at, None));
            input(cx, &fx, mouse_down(at));
            input(cx, &fx, mouse_move(to, Some(gpui_kit::MouseButton::Left)));
            input(cx, &fx, mouse_up(to));
            settle(cx, &fx);
        };
        drag(cx);
        assert!(full(cx), "beside {beside}: a drag at fit");
        keys(cx, &fx, "=");
        click_at(cx, &fx, at, 1);
        drag(cx);
        assert!(full(cx), "beside {beside}: zoomed");
        keys(cx, &fx, "0");
        assert!(full(cx));

        click_at(cx, &fx, at, 1);
        settle(cx, &fx);
        assert!(!full(cx), "beside {beside}: goes back");
        assert!(preview(cx, &fx, |p| p.subject().is_some()), "to the pane");
    }
}

/// #2593: in the preview pane's full screen the close shortcut closes the
/// pane or tab, as with the preview docked.
#[gpui_kit::test]
fn the_close_shortcut_in_full_screen_closes_the_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    landscape(cx, &fx);
    run(cx, &fx, CommandId::SplitRight);
    let panes = |cx: &mut TestAppContext| {
        fx.ws
            .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len())
    };
    assert_eq!(panes(cx), 2);
    select(cx, &fx, "la");
    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen() && !p.is_modal()));
    keys(cx, &fx, "ctrl-w");
    assert_eq!(panes(cx), 1);
}

/// #2602: the shortcut that opens the large card closes it, whatever keys it
/// is on, but the repeats of holding it down do not.
#[gpui_kit::test]
fn the_large_card_closes_with_the_shortcut_that_opened_it(cx: &mut TestAppContext) {
    for docked in [false, true] {
        let fx = fixture(cx);
        if docked {
            show_preview(cx, &fx);
        }
        for shortcut in ["ctrl-enter", "ctrl-shift-y"] {
            if shortcut != "ctrl-enter" {
                cx.update(|cx| {
                    let mut keys = explorer_gpui::domain::keybindings::Overrides::new();
                    keys.insert("view.openLargePreview".into(), Some("Ctrl+Shift+Y".into()));
                    AppState::set_keybindings(cx, keys);
                });
            }
            for name in ["pic1", "notes"] {
                select(cx, &fx, name);
                keys(cx, &fx, shortcut);
                assert!(preview(cx, &fx, |p| p.is_modal()), "{name}: opens");
                let held = gpui_kit::KeyDownEvent {
                    keystroke: gpui_kit::Keystroke::parse(shortcut).unwrap(),
                    is_held: true,
                    prefer_character_input: false,
                };
                with_window(cx, &fx, |w, cx| {
                    w.dispatch_event(held.to_platform_input(), cx);
                });
                assert!(preview(cx, &fx, |p| p.is_modal()), "{name}: a repeat");
                keys(cx, &fx, shortcut);
                assert!(!preview(cx, &fx, |p| p.is_fullscreen()), "{name}: closes");
            }
        }
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// #2598: a picture shown in the large card before opens at once, in the
/// first frame and without another decode, the preview pane shown or not.
/// Closing the window lets go of it.
#[gpui_kit::test]
fn the_large_card_opens_again_at_once(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let original = landscape(cx, &fx);
    let decoded = cx.update(|cx| AppState::get(cx).decoded.clone());
    let started = || decoded.lock().unwrap().started();
    for docked in [false, true] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.show_preview_pane = docked));
        settle(cx, &fx);
        keys(cx, &fx, "ctrl-enter");
        settle(cx, &fx);
        assert_eq!(decoded.lock().unwrap().pixels(&original), Some(2000 * 1500));
        keys(cx, &fx, "escape");
        settle(cx, &fx);
        let before = started();
        cx.simulate_keystrokes(fx.handle, "ctrl-enter");
        with_window(cx, &fx, |w, _| {
            assert!(w.try_find("preview-card").is_some(), "docked {docked}");
            let waits = w.try_find("preview-card-wait").is_some();
            assert!(!waits, "docked {docked}: the picture is there");
        });
        assert_eq!(started(), before, "docked {docked}: no decode");
        keys(cx, &fx, "escape");
    }
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
    drop(fx);
    cx.update(|_| {}); // released as the app flushes its effects
    assert_eq!(decoded.lock().unwrap().pixels(&original), None);
}

/// #2520: the close shortcut closes the large preview, whatever keys it is
/// on, and nothing behind it; the next one closes what it always did.
#[gpui_kit::test]
fn the_close_shortcut_closes_the_large_preview_first(cx: &mut TestAppContext) {
    for (docked, shortcut) in [(false, None), (true, None), (false, Some("Ctrl+Shift+Y"))] {
        let fx = fixture(cx);
        let close = match shortcut {
            Some(own) => {
                cx.update(|cx| {
                    let mut keys = explorer_gpui::domain::keybindings::Overrides::new();
                    keys.insert("surface.close".into(), Some(own.into()));
                    AppState::set_keybindings(cx, keys);
                });
                "ctrl-shift-y"
            }
            None => "ctrl-w",
        };
        if docked {
            show_preview(cx, &fx);
        }
        run(cx, &fx, CommandId::SplitRight);
        let panes = |cx: &mut TestAppContext| {
            fx.ws
                .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len())
        };
        for name in ["pic1", "notes"] {
            select(cx, &fx, name);
            keys(cx, &fx, "ctrl-enter");
            assert!(preview(cx, &fx, |p| p.is_modal()), "{name}");
            keys(cx, &fx, close);
            assert!(!preview(cx, &fx, |p| p.is_modal()), "{name}: closed");
            assert_eq!(panes(cx), 2, "{name}: the panes stay");
        }
        keys(cx, &fx, close);
        assert_eq!(panes(cx), 1, "then the pane, docked preview or not");
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// The fullscreen picture is fitted to the window and centred (`max-width`
/// / `max-height: 100%`, `object-fit: contain`, flex centring) in the
/// first frame fullscreen draws, at the original's resolution, and the
/// readout says 100% at fit like the WebView's `fs-zoom-indicator`.
#[gpui_kit::test]
fn fullscreen_fits_and_centres_the_picture_in_its_first_frame(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let original = landscape(cx, &fx);
    let docked = bounds(cx, &fx, "preview-image");
    assert!(docked.size.width < px(WINDOW.0 / 2.), "docked: {docked:?}");

    let first = click_then_bounds(cx, &fx, "preview-image", "preview-image");
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    let check = |b: Bounds<gpui_kit::Pixels>, when: &str| {
        // 4:3 in 1200×800: the height limits it.
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        assert!((w / h - 4. / 3.).abs() < 0.01, "{when}: keeps 4:3 ({b:?})");
        assert!(
            (h - WINDOW.1).abs() < 0.5,
            "{when}: fills the height ({b:?})"
        );
        let c = b.center();
        assert!(
            (f32::from(c.x) - WINDOW.0 / 2.).abs() < 0.5
                && (f32::from(c.y) - WINDOW.1 / 2.).abs() < 0.5,
            "{when}: centred in the window ({b:?})"
        );
    };
    check(first, "first frame");
    assert!(texts(cx, &fx).contains(&"100%".to_string()), "fit is 100%");
    assert_eq!(
        preview(cx, &fx, |p| p.image_source().map(str::to_string)),
        Some(original),
        "fullscreen draws the original, not the pane's rendition"
    );
    settle(cx, &fx);
    check(bounds(cx, &fx, "preview-image"), "settled");
}

/// Leaving fullscreen puts the docked picture back exactly as it was,
/// fitted to the pane, in the first frame: no zoom, pan or fullscreen
/// size leaks into the dock.
/// `.preview-pane.fullscreen { zoom: calc(1 / var(--app-zoom)) }`: the
/// fullscreen pane cancels the app zoom, so its chrome stays at 100%: the
/// zoom pill (12px text, 4px 12px padding, 16px up) and the 28px exit
/// button 12px from the corner. The parity report measured GPUI's pill at
/// about 1.4x the WebView's at 140%, and its button lower and larger.
#[gpui_kit::test]
fn fullscreen_chrome_ignores_the_app_zoom(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 140.));
    settle(cx, &fx);
    landscape(cx, &fx);
    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    let window = with_window(cx, &fx, |w, _| w.viewport_size());
    let exit = bounds(cx, &fx, "preview-fullscreen-exit");
    assert!(
        (exit.size.width - px(28.)).abs() < px(0.5) && (exit.size.height - px(28.)).abs() < px(0.5),
        "28px at any zoom: {exit:?}"
    );
    assert!((exit.top() - px(12.)).abs() < px(0.5), "{exit:?}");
    assert!(
        (window.width - exit.right() - px(12.)).abs() < px(0.5),
        "{exit:?}"
    );
    let pill = bounds(cx, &fx, "preview-zoom-indicator");
    assert!(pill.size.height < px(28.), "a 100% pill: {pill:?}");
    assert!(
        (window.height - pill.bottom() - px(16.)).abs() < px(0.5),
        "{pill:?}"
    );
    // A picture smaller than the window shows at its natural size, not
    // the app zoom's.
    keys(cx, &fx, "escape");
    image::RgbImage::from_pixel(64, 48, image::Rgb([200, 30, 30]))
        .save(fx.root.join("tiny.png"))
        .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    select(cx, &fx, "ti");
    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    let pic = bounds(cx, &fx, "preview-image");
    assert!(
        (pic.size.width - px(64.)).abs() < px(0.5) && (pic.size.height - px(48.)).abs() < px(0.5),
        "natural size at 140%: {pic:?}"
    );
}

#[gpui_kit::test]
fn leaving_fullscreen_restores_the_docked_picture_in_its_first_frame(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    landscape(cx, &fx);
    let docked = bounds(cx, &fx, "preview-image");
    let area = bounds(cx, &fx, "preview-image-area");
    let docked_source = preview(cx, &fx, |p| p.image_source().map(str::to_string));

    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    keys(cx, &fx, "=");
    keys(cx, &fx, "right");
    assert!(texts(cx, &fx).contains(&"125%".to_string()), "zoomed");

    let first = click_then_bounds(cx, &fx, "preview-fullscreen-exit", "preview-image");
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()));
    assert_eq!(first, docked, "first docked frame");
    assert!(
        first.origin.x >= area.origin.x && first.right() <= area.right(),
        "inside the pane: {first:?} in {area:?}"
    );
    settle(cx, &fx);
    assert_eq!(bounds(cx, &fx, "preview-image"), docked, "settled");
    assert_eq!(
        preview(cx, &fx, |p| p.image_source().map(str::to_string)),
        docked_source,
        "the pane's rendition again"
    );
}

fn input(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn scroll(
    at: gpui_kit::Point<gpui_kit::Pixels>,
    dy: f32,
    modifiers: gpui_kit::Modifiers,
) -> gpui_kit::PlatformInput {
    gpui_kit::ScrollEvent {
        position: at,
        delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers,
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: Default::default(),
    }
    .to_platform_input()
}

fn mouse_down(at: gpui_kit::Point<gpui_kit::Pixels>) -> gpui_kit::PlatformInput {
    gpui_kit::MouseDownEvent {
        button: gpui_kit::MouseButton::Left,
        position: at,
        modifiers: Default::default(),
        click_count: 1,
        first_mouse: false,
    }
    .to_platform_input()
}

fn mouse_move(
    at: gpui_kit::Point<gpui_kit::Pixels>,
    button: Option<gpui_kit::MouseButton>,
) -> gpui_kit::PlatformInput {
    gpui_kit::MouseMoveEvent {
        position: at,
        pressed_button: button,
        modifiers: Default::default(),
    }
    .to_platform_input()
}

fn mouse_up(at: gpui_kit::Point<gpui_kit::Pixels>) -> gpui_kit::PlatformInput {
    gpui_kit::MouseUpEvent {
        button: gpui_kit::MouseButton::Left,
        position: at,
        modifiers: Default::default(),
        click_count: 1,
    }
    .to_platform_input()
}

#[gpui_kit::test]
fn double_clicking_text_goes_fullscreen_and_the_close_button_exits(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "lo");
    with_window(cx, &fx, |w, cx| w.double_click("preview-content", cx));
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    keys(cx, &fx, "down");
    assert_eq!(
        selected_name(cx, &fx),
        ["long.rs"],
        "Down scrolls text, it does not step"
    );
    with_window(cx, &fx, |w, cx| w.click("preview-fullscreen-exit", cx));
    settle(cx, &fx);
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()));
}

/// The Markdown preview's `linked.md` and where its link "example" is
/// drawn.
fn linked_markdown(cx: &mut TestAppContext, fx: &Fixture) -> Bounds<gpui_kit::Pixels> {
    fs::write(
        fx.root.join("linked.md"),
        "Read [example](https://example.com) first.\n",
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, fx);
    show_preview(cx, fx);
    select(cx, fx, "li");
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.text().contains("example"))
            .map(|t| t.bounds())
    })
    .expect("the link is drawn")
}

/// A press and release at `at` counting `count` clicks.
fn click_at(cx: &mut TestAppContext, fx: &Fixture, at: Point<gpui_kit::Pixels>, count: usize) {
    input(
        cx,
        fx,
        gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Left,
            position: at,
            modifiers: Default::default(),
            click_count: count,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    input(
        cx,
        fx,
        gpui_kit::MouseUpEvent {
            button: gpui_kit::MouseButton::Left,
            position: at,
            modifiers: Default::default(),
            click_count: count,
        }
        .to_platform_input(),
    );
}

/// A click on a Markdown link opens it (`target="_blank"`), and a click
/// beside it does not.
#[gpui_kit::test]
fn a_click_on_a_markdown_link_opens_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let text = linked_markdown(cx, &fx);
    let link = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.text().contains("example"))
            .map(|t| t.bounds())
    })
    .unwrap();
    // "Read " precedes the link: a point just inside the text's start is
    // not on it.
    let beside = point(text.origin.x + px(4.), text.center().y);
    input(cx, &fx, mouse_move(beside, None));
    click_at(cx, &fx, beside, 1);
    settle(cx, &fx);
    assert_eq!(cx.opened_url(), None, "beside the link");
    let _ = link;
    // The middle of "example" (glyphs 5 to 11 of "Read example first.",
    // in a text box ~35 test-font glyphs wide). The old point, 8/23 of the
    // box, sat 0.5px before the link's end, which the body's -0.14px
    // tracking moves 1.7px left: the hit test reads the spaced glyphs.
    let on = point(
        text.origin.x + text.size.width * (5.5 / 23.),
        text.center().y,
    );
    input(cx, &fx, mouse_move(on, None));
    click_at(cx, &fx, on, 1);
    settle(cx, &fx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com"));
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()));
}

/// `markdown.ts` `safeUrl`: a link to another scheme (`javascript:`,
/// `file:`, `data:`) is drawn as its text and opens nothing, nor does a
/// relative link; a web link opens.
#[gpui_kit::test]
fn a_markdown_link_to_another_scheme_opens_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let links = [
        ("webone", "https://example.org"),
        ("filelink", "file:///etc/passwd"),
        ("scriptlink", "javascript:alert(1)"),
        ("datalink", "data:text/html,x"),
        ("relativelink", "other.md"),
        ("webtwo", "https://example.com"),
    ];
    let doc: String = links
        .iter()
        .map(|(label, url)| format!("[{label}]({url})\n\n"))
        .collect();
    fs::write(fx.root.join("links.md"), doc).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "li");
    for (label, url) in links {
        let text = with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.text() == label)
                .map(|t| t.bounds())
        })
        .expect("drawn, as a link or as its text");
        // On its first letters: the text's box spans the line.
        let on = point(text.origin.x + px(8.), text.center().y);
        let before = cx.opened_url();
        input(cx, &fx, mouse_move(on, None));
        click_at(cx, &fx, on, 1);
        settle(cx, &fx);
        let opened = cx.opened_url();
        if url.starts_with("https:") {
            assert_eq!(opened.as_deref(), Some(url), "a web link opens");
        } else {
            assert_eq!(opened, before, "{url} opens nothing");
        }
    }
}

/// PR2-PR1-1 (`markdown.ts` image renderer): a Markdown image is never
/// drawn. A web image is a link reading "alt (image)" that a click opens;
/// a local or `data:` one is its alt text, or its URL without alt text;
/// nothing is read from the disk or the network for either.
#[gpui_kit::test]
fn markdown_images_draw_as_the_webviews_placeholders(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(
        fx.root.join("pics.md"),
        "![a cat](https://example.com/cat.png)\n\n\
         ![a dog](dog.png)\n\n\
         ![](https://example.com/bare.png)\n\n\
         ![](data:image/png;base64,AAAA)\n\n\
         ![ref cat][c]\n\n\
         [c]: https://example.com/ref.png\n",
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "pics");
    let drawn = |cx: &mut TestAppContext, text: &str| {
        with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.text() == text)
                .map(|t| t.bounds())
        })
    };
    for text in [
        "a cat (image)",
        "a dog",
        "https://example.com/bare.png (image)",
        "data:image/png;base64,AAAA",
        "ref cat (image)",
    ] {
        assert!(
            drawn(cx, text).is_some(),
            "{text:?} is drawn: {:?}",
            with_window(cx, &fx, |w, _| gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect::<Vec<_>>())
        );
    }
    for (text, url) in [
        ("a cat (image)", "https://example.com/cat.png"),
        ("ref cat (image)", "https://example.com/ref.png"),
    ] {
        let at = drawn(cx, text).unwrap();
        let on = point(at.origin.x + px(8.), at.center().y);
        input(cx, &fx, mouse_move(on, None));
        click_at(cx, &fx, on, 1);
        settle(cx, &fx);
        assert_eq!(cx.opened_url().as_deref(), Some(url), "{text} opens");
    }
    let dog = drawn(cx, "a dog").unwrap();
    let on = point(dog.origin.x + px(8.), dog.center().y);
    let before = cx.opened_url();
    input(cx, &fx, mouse_move(on, None));
    click_at(cx, &fx, on, 1);
    settle(cx, &fx);
    assert_eq!(
        cx.opened_url(),
        before,
        "a local image's alt text opens nothing"
    );
}

/// `preview-resize-contract.spec.ts`: a double click on a Markdown link
/// is the link's (it opens), not the pane's fullscreen gesture.
#[gpui_kit::test]
fn double_clicking_a_markdown_link_is_not_the_fullscreen_gesture(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(
        fx.root.join("linked.md"),
        "[example](https://example.com)\n\nPlain text.\n",
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "li");
    let link = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.text() == "example")
            .map(|t| t.bounds())
    })
    .expect("the link is drawn");
    // On the link's first letters (its text box spans the line), then a
    // double click: the second press counts two.
    let at = point(link.origin.x + px(8.), link.center().y);
    input(cx, &fx, mouse_move(at, None));
    for count in [1, 2] {
        click_at(cx, &fx, at, count);
    }
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com"));
    assert!(
        !preview(cx, &fx, |p| p.is_fullscreen()),
        "the link kept its double click"
    );
    // The same gesture on the pane's text does go fullscreen.
    with_window(cx, &fx, |w, cx| w.double_click("preview-content", cx));
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
}

// ── Dock position and size ────────────────────────────────────────────────

#[gpui_kit::test]
fn dock_commands_move_the_pane_and_show_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "no");
    let list_alone = bounds(cx, &fx, "pane-1");
    run(cx, &fx, CommandId::PreviewPanePositionRight);
    let dock = bounds(cx, &fx, "preview-dock");
    let list = bounds(cx, &fx, "pane-1");
    assert_eq!(dock.size.width, px(280.), "default width");
    assert!(
        dock.origin.x >= list.origin.x + list.size.width,
        "right of the files"
    );
    assert!(
        list.size.width < list_alone.size.width,
        "the file list (and its tile tracks) narrow to make room"
    );

    run(cx, &fx, CommandId::CyclePreviewPanePosition);
    let dock = bounds(cx, &fx, "preview-dock");
    let list = bounds(cx, &fx, "pane-1");
    assert_eq!(dock.size.height, px(240.), "default height");
    assert!(
        dock.origin.y >= list.origin.y + list.size.height,
        "below the files"
    );

    run(cx, &fx, CommandId::CyclePreviewPanePosition);
    let dock = bounds(cx, &fx, "preview-dock");
    let list = bounds(cx, &fx, "pane-1");
    assert!(
        dock.origin.y + dock.size.height <= list.origin.y,
        "above the files"
    );

    // Auto in a 1200×800 (wide) window docks right.
    run(cx, &fx, CommandId::CyclePreviewPanePosition);
    let dock = bounds(cx, &fx, "preview-dock");
    assert_eq!(dock.size.width, px(280.));
    assert_eq!(
        fx.ws.read_with(cx, |_, cx| AppState::get(cx)
            .settings
            .preview_pane_position
            .clone()),
        "auto"
    );

    run(cx, &fx, CommandId::TogglePreviewPane);
    assert!(!shown(cx, &fx, "preview-pane"));
    run(cx, &fx, CommandId::PreviewPanePositionBottom);
    assert!(
        shown(cx, &fx, "preview-pane"),
        "docking reveals a hidden pane"
    );
}

#[gpui_kit::test]
fn dragging_the_edge_resizes_within_bounds_and_persists(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    let dock = bounds(cx, &fx, "preview-dock");
    let y = dock.origin.y + dock.size.height / 2.;
    let edge = dock.origin.x + px(1.);
    with_window(cx, &fx, |w, cx| {
        w.drag(Point::new(edge, y), Point::new(edge - px(100.), y), cx)
    });
    settle(cx, &fx);
    let width = |cx: &mut TestAppContext| bounds(cx, &fx, "preview-dock").size.width;
    let stored = |cx: &mut TestAppContext| {
        fx.ws
            .read_with(cx, |_, cx| AppState::get(cx).settings.preview_pane_width)
    };
    assert!(
        (f32::from(width(cx)) - 380.).abs() <= 2.,
        "grew by the drag: {:?}",
        width(cx)
    );
    assert_eq!(stored(cx), f32::from(width(cx)), "persisted on release");

    let dock = bounds(cx, &fx, "preview-dock");
    let edge = dock.origin.x + px(1.);
    with_window(cx, &fx, |w, cx| {
        w.drag(Point::new(edge, y), Point::new(px(10.), y), cx)
    });
    settle(cx, &fx);
    assert_eq!(width(cx), px(600.), "capped at the maximum");
    assert_eq!(stored(cx), 600.);

    let dock = bounds(cx, &fx, "preview-dock");
    let edge = dock.origin.x + px(1.);
    with_window(cx, &fx, |w, cx| {
        w.drag(Point::new(edge, y), Point::new(px(1190.), y), cx)
    });
    settle(cx, &fx);
    assert_eq!(width(cx), px(160.), "held at the minimum");
    assert_eq!(stored(cx), 160.);

    // The bottom dock resizes its height from its top edge.
    run(cx, &fx, CommandId::PreviewPanePositionBottom);
    let dock = bounds(cx, &fx, "preview-dock");
    let x = dock.origin.x + dock.size.width / 2.;
    let edge = dock.origin.y + px(1.);
    with_window(cx, &fx, |w, cx| {
        w.drag(Point::new(x, edge), Point::new(x, edge - px(60.)), cx)
    });
    settle(cx, &fx);
    let height = bounds(cx, &fx, "preview-dock").size.height;
    assert!((f32::from(height) - 300.).abs() <= 2., "taller: {height:?}");
    let stored_height = fx
        .ws
        .read_with(cx, |_, cx| AppState::get(cx).settings.preview_pane_height);
    assert_eq!(stored_height, f32::from(height), "height persisted");
    assert_eq!(stored(cx), 160., "width untouched by a height drag");
}

/// A tall top or bottom dock yields to a short window: the file list keeps
/// a usable height, the dock stays inside the window, and the saved height
/// is untouched, so a taller window restores it (R:comp-28, #699).
#[gpui_kit::test]
fn a_vertical_dock_never_starves_the_file_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    run(cx, &fx, CommandId::PreviewPanePositionBottom);
    cx.update(|cx| AppState::update_settings(cx, |s| s.preview_pane_height = 600.));
    settle(cx, &fx);
    let pane_id = fx.ws.read_with(cx, |ws, cx| {
        format!("pane-{}", ws.active_pane().read(cx).id)
    });
    let vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(size(px(1200.), px(520.)));
    settle(cx, &fx);
    let list = with_window(cx, &fx, |w, _| w.find(pane_id.clone()).bounds());
    let column = bounds(cx, &fx, "pane-column");
    let dock = bounds(cx, &fx, "preview-dock");
    // The WebView floors the pane (navigation bar included, it lives in
    // `ExplorerPane`) at 120px: `max-height: calc(100% - 120px)`.
    assert!(
        column.size.height >= px(119.5),
        "the pane keeps its 120px floor: {column:?}"
    );
    assert!(
        list.size.height >= px(70.),
        "the file list stays usable: {list:?}"
    );
    assert!(
        dock.bottom() <= px(520.),
        "the dock stays in the window: {dock:?}"
    );
    let stored = fx
        .ws
        .read_with(cx, |_, cx| AppState::get(cx).settings.preview_pane_height);
    assert_eq!(stored, 600., "the preferred height is kept");
    let vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(size(px(1200.), px(1100.)));
    settle(cx, &fx);
    assert_eq!(
        bounds(cx, &fx, "preview-dock").size.height,
        px(600.),
        "a taller window restores it"
    );
}

/// The next file takes its place (#2491); with none left the preview closes.
#[gpui_kit::test]
fn a_fullscreen_file_deleted_on_disk_gives_way_to_the_next(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "no");
    with_window(cx, &fx, |w, cx| w.double_click("preview-content", cx));
    settle(cx, &fx);
    let full = |cx: &mut TestAppContext| {
        preview(cx, &fx, |p| {
            let shown = p.subject().map(|s| s.path.clone());
            shown.filter(|_| p.is_fullscreen())
        })
    };
    let notes = fx.root.join("notes.txt");
    assert_eq!(full(cx), Some(s(&notes)));
    // Refreshes are two seconds apart (`domain::refresh`).
    let removed = |cx: &mut TestAppContext| {
        fx.watcher.changed(&fx.root);
        cx.executor().advance_clock(Duration::from_secs(2));
        settle(cx, &fx);
    };
    fs::remove_file(&notes).unwrap();
    removed(cx);
    let next = full(cx).expect("the next file, as large");
    assert_eq!(selected_name(cx, &fx), [paths_name(&next)]);
    let entries = || fs::read_dir(&fx.root).unwrap().map(|e| e.unwrap());
    let files: Vec<_> = (entries().filter(|e| e.file_type().unwrap().is_file())).collect();
    for entry in files {
        fs::remove_file(entry.path()).unwrap();
    }
    removed(cx);
    assert_eq!(full(cx), None);
    keys(cx, &fx, "ctrl-a");
    let shown = entries().filter(|e| !paths_name(&s(&e.path())).starts_with('.'));
    assert_eq!(
        selected_name(cx, &fx).len(),
        shown.count(),
        "the file list has the keys"
    );
}

fn paths_name(path: &str) -> String {
    explorer_gpui::domain::paths::basename(path).to_string()
}

/// Whether the preview keeps `path` decoded.
fn image_cached(cx: &mut TestAppContext, path: &Path) -> bool {
    cx.update(|cx| cx.has_asset::<explorer_gpui::ui::preview::picture::PreviewPicture>(&s(path)))
}

/// Records every state the preview shows, as its observers see it.
fn record_states(
    cx: &mut TestAppContext,
    fx: &Fixture,
) -> Rc<std::cell::RefCell<Vec<PreviewContent>>> {
    let log = Rc::new(std::cell::RefCell::new(Vec::new()));
    let preview = fx.ws.read_with(cx, |ws, _| ws.preview().clone());
    let sink = log.clone();
    cx.update(|cx| {
        cx.observe(&preview, move |p, cx| {
            sink.borrow_mut().push(p.read(cx).content().clone())
        })
        .detach()
    });
    log
}

fn loading_seen(log: &std::cell::RefCell<Vec<PreviewContent>>) -> bool {
    log.borrow()
        .iter()
        .any(|c| matches!(c, PreviewContent::Loading { .. }))
}

/// `preview-image-cache.ts` (#1014): going back to an image shows it at
/// once, with no loading state, from the decoded copy kept for it. Hiding
/// the preview keeps the last few for the large card (#2598), and an edited
/// file is read again.
#[gpui_kit::test]
fn a_revisited_image_shows_at_once_until_it_changes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let pic2 = fx.root.join("pic2.png");
    show_preview(cx, &fx);
    let log = record_states(cx, &fx);
    select(cx, &fx, "pic2");
    assert!(loading_seen(&log), "a first visit loads");
    assert!(
        image_cached(cx, &pic2),
        "shown images load through the cache"
    );
    select(cx, &fx, "no");
    assert!(
        image_cached(cx, &pic2),
        "a shown image stays decoded for a revisit"
    );
    // pic1 is drawn whole (smaller than the dock's rendition bucket).
    select(cx, &fx, "pic1");
    assert!(
        matches!(content(cx, &fx), PreviewContent::Image { rendition: None, ref path, .. } if path.ends_with("pic1.png")),
        "{:?}",
        content(cx, &fx)
    );
    select(cx, &fx, "no");
    log.borrow_mut().clear();
    select(cx, &fx, "pic2");
    assert!(
        !loading_seen(&log),
        "pic1 (passed by type-ahead) and pic2 come back with no loading frame: {:?}",
        log.borrow()
    );
    assert!(
        matches!(content(cx, &fx), PreviewContent::Image { ref path, .. } if path.ends_with("pic2.png"))
    );
    assert!(labelled(cx, &fx, "Pixels: 4 \u{d7} 5"));

    keys(cx, &fx, "space");
    assert!(!shown(cx, &fx, "preview-pane"));
    assert!(image_cached(cx, &pic2), "hidden: the last ones are kept");

    // An edit on disk shows the new pixels: a new version never hits, and
    // the old decoded copy is dropped, so the file is read again.
    keys(cx, &fx, "space");
    select(cx, &fx, "pic2");
    image::RgbaImage::new(8, 6).save(&pic2).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(labelled(cx, &fx, "Pixels: 8 \u{d7} 6"));
    assert!(image_cached(cx, &pic2), "reloaded");
}

/// The decoded picture the pane draws: its first frame's size and its
/// frame count.
fn drawn_picture(cx: &mut TestAppContext, fx: &Fixture) -> Option<((i32, i32), usize)> {
    use explorer_gpui::ui::preview::picture::PreviewPicture;
    let source = preview(cx, fx, |p| p.image_source().map(str::to_string))?;
    for _ in 0..2 {
        let drawn = cx.update(|cx| cx.fetch_asset::<PreviewPicture>(&source));
        if let Some(picture) = drawn {
            let picture = picture.ok()?;
            let size = picture.size(0);
            return Some(((size.width.0, size.height.0), picture.frame_count()));
        }
        settle(cx, fx);
    }
    None
}

/// The pane's own picture loader keeps to the decode budget (#208, A:185):
/// a small animation animates, one too large to keep whole draws its first
/// frame with its real Pixels, and content whose real format is over the
/// budget is refused whatever its name.
#[gpui_kit::test]
fn pictures_are_decoded_within_the_budget(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fn gif(w: u16, h: u16, frames: u32) -> Vec<u8> {
        let mut b = b"GIF89a".to_vec();
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.extend([0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
        for _ in 0..frames {
            b.extend([0x21, 0xF9, 4, 0, 10, 0, 0, 0]);
            b.extend([0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 1, 0x44, 0]);
        }
        b.push(0x3B);
        b
    }
    fs::write(fx.root.join("anim.gif"), gif(30, 20, 12)).unwrap();
    // 20 frames of 2048² would keep 320 MiB.
    fs::write(fx.root.join("big.gif"), gif(2048, 2048, 20)).unwrap();
    fs::write(fx.root.join("bomb.svg"), gif(65_535, 65_535, 2)).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);

    select(cx, &fx, "an");
    assert_eq!(drawn_picture(cx, &fx), Some(((30, 20), 12)), "animates");
    select(cx, &fx, "big");
    assert_eq!(pixels_row(cx, &fx).as_deref(), Some("2048 \u{d7} 2048"));
    let big = fx.root.join("big.gif");
    assert!(image_cached(cx, &big), "drawn through the pane's loader");
    let unbounded = gpui_kit::Resource::from(big.clone());
    assert!(
        !cx.update(|cx| cx.has_asset::<gpui_kit::ImgResourceLoader>(&unbounded)),
        "never through GPUI's own"
    );
    assert_eq!(
        drawn_picture(cx, &fx),
        Some(((2048, 2048), 1)),
        "its first frame, still"
    );
    select(cx, &fx, "bo");
    assert!(labelled(cx, &fx, "Cannot preview image"));
    assert!(!shown(cx, &fx, "preview-image"));
}

/// A file rewritten under the same path while its picture is remembered
/// draws the new pixels on a revisit: the old decode is dropped as stale,
/// not served again under the same path.
#[gpui_kit::test]
fn a_revisit_after_an_edit_draws_the_new_pixels(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let pic2 = fx.root.join("pic2.png");
    show_preview(cx, &fx);
    select(cx, &fx, "pic2");
    assert_eq!(drawn_picture(cx, &fx), Some(((4, 5), 1)));
    select(cx, &fx, "no");
    assert!(image_cached(cx, &pic2), "remembered");
    image::RgbaImage::new(8, 6).save(&pic2).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    select(cx, &fx, "pic2");
    assert_eq!(pixels_row(cx, &fx).as_deref(), Some("8 \u{d7} 6"));
    assert_eq!(
        drawn_picture(cx, &fx),
        Some(((8, 6), 1)),
        "the new pixels, not the old decode"
    );
}

/// Writes a `w`×`h` 32-bit BMP (`w`·`h` = 20 keeps the file size) to
/// `path`, modified `nanos` past one fixed second.
fn same_second_bmp(path: &Path, (w, h): (u32, u32), nanos: u32) {
    image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255]))
        .save_with_format(path, image::ImageFormat::Bmp)
        .unwrap();
    let at = std::time::UNIX_EPOCH + Duration::new(1_700_000_000, nanos);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

/// Lesson 2046: a rewrite in the same second that keeps the file's size is
/// still a new version. The pane shows it, whether the file is on screen or
/// revisited from the cache.
#[gpui_kit::test]
fn a_same_second_same_size_rewrite_shows_the_new_picture(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let bmp = fx.root.join("same.bmp");
    same_second_bmp(&bmp, (4, 5), 100_000_000);
    let first = fs::metadata(&bmp).unwrap().len();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "same");
    assert_eq!(pixels_row(cx, &fx).as_deref(), Some("4 \u{d7} 5"));

    // Revisited after the rewrite.
    select(cx, &fx, "pic2");
    same_second_bmp(&bmp, (5, 4), 900_000_000);
    assert_eq!(fs::metadata(&bmp).unwrap().len(), first, "same size");
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    select(cx, &fx, "same");
    assert_eq!(
        pixels_row(cx, &fx).as_deref(),
        Some("5 \u{d7} 4"),
        "the revisit is the new version"
    );

    // Rewritten while shown.
    same_second_bmp(&bmp, (4, 5), 500_000_000);
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(
        pixels_row(cx, &fx).as_deref(),
        Some("4 \u{d7} 5"),
        "the shown file reloads"
    );
}

/// `preview-image-revisit.spec.ts`: a revisit draws what was shown, with no
/// busy frame: the docked rendition docked, the original fullscreen (also
/// when fullscreen steps back to it), and the rendition again once docked.
#[gpui_kit::test]
fn revisits_draw_the_rendition_docked_and_the_original_fullscreen(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    // Lay the picture out once, so the next load is sized to the dock.
    select(cx, &fx, "pic2");
    let wide = fx.root.join("wide.png");
    image::RgbImage::from_pixel(3000, 1500, image::Rgb([30, 120, 200]))
        .save(&wide)
        .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    select(cx, &fx, "w");
    let source =
        |cx: &mut TestAppContext| preview(cx, &fx, |p| p.image_source().map(str::to_string));
    let rendition = source(cx).unwrap();
    assert_ne!(rendition, s(&wide), "docked draws a rendition");
    let log = record_states(cx, &fx);
    select(cx, &fx, "pic2");
    log.borrow_mut().clear();
    select(cx, &fx, "w");
    assert!(!loading_seen(&log), "docked revisit: {:?}", log.borrow());
    assert_eq!(source(cx), Some(rendition.clone()), "the same rendition");

    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    assert_eq!(source(cx), Some(s(&wide)), "fullscreen draws the original");
    keys(cx, &fx, "left");
    assert_ne!(
        preview(cx, &fx, |p| p.subject().map(|s| s.name.clone())),
        Some("wide.png".into())
    );
    log.borrow_mut().clear();
    keys(cx, &fx, "right");
    assert!(
        !loading_seen(&log),
        "fullscreen revisit: {:?}",
        log.borrow()
    );
    assert_eq!(source(cx), Some(s(&wide)));

    keys(cx, &fx, "escape");
    select(cx, &fx, "pic2");
    log.borrow_mut().clear();
    select(cx, &fx, "w");
    assert!(!loading_seen(&log), "docked again: {:?}", log.borrow());
    assert_eq!(
        source(cx),
        Some(rendition),
        "the rendition, not the original"
    );
}

// ── Selection stability (`preview-selection-stability.spec.ts`) ─────────

/// Holds preview loads open until released, so a test sees the pane while
/// a load runs.
#[derive(Default)]
struct HeldLoads {
    hold: std::sync::atomic::AtomicBool,
    waiting: std::sync::Mutex<Vec<futures::channel::oneshot::Sender<()>>>,
}

struct Holding(Arc<HeldLoads>);

impl explorer_gpui::model::preview::Loader for Holding {
    fn load(
        &self,
        subject: explorer_gpui::model::preview::PreviewSubject,
    ) -> futures::future::BoxFuture<'static, PreviewContent> {
        let (tx, rx) = futures::channel::oneshot::channel();
        if self.0.hold.load(std::sync::atomic::Ordering::SeqCst) {
            self.0.waiting.lock().unwrap().push(tx);
        } else {
            drop(tx);
        }
        Box::pin(async move {
            let _ = rx.await;
            explorer_gpui::model::preview::load(&subject)
        })
    }
}

impl HeldLoads {
    fn install(cx: &mut TestAppContext) -> Arc<Self> {
        let held = Arc::new(Self::default());
        let loader = Holding(held.clone());
        cx.update(|cx| cx.global_mut::<AppState>().preview_loader = Arc::new(loader));
        held
    }

    fn hold(&self, on: bool) {
        self.hold.store(on, std::sync::atomic::Ordering::SeqCst);
    }

    fn release(&self) {
        for tx in self.waiting.lock().unwrap().drain(..) {
            let _ = tx.send(());
        }
    }
}

/// Runs the scheduler and draws without waiting for a held load.
fn frame(cx: &mut TestAppContext, fx: &Fixture) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
    }
}

fn pixels_row(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    info(cx, fx)
        .into_iter()
        .find(|(label, _)| label == "Pixels")
        .map(|(_, value)| value)
}

/// Fullscreen left while its picture still loads: the load skipped the
/// rendition, so the dock's is fetched once the load lands.
#[gpui_kit::test]
fn leaving_fullscreen_mid_load_still_fetches_the_docks_rendition(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let held = HeldLoads::install(cx);
    for name in ["wide-a.png", "wide-b.png"] {
        image::RgbImage::from_pixel(6400, 3200, image::Rgb([30, 120, 200]))
            .save(fx.root.join(name))
            .unwrap();
    }
    refresh(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "wide-a");
    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    held.hold(true);
    cx.simulate_keystrokes(fx.handle, "right");
    frame(cx, &fx);
    assert!(matches!(content(cx, &fx), PreviewContent::Loading { .. }));
    cx.simulate_keystrokes(fx.handle, "escape");
    frame(cx, &fx);
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()));
    held.release();
    settle(cx, &fx);
    let shown = content(cx, &fx);
    assert!(
        matches!(&shown, PreviewContent::Image { path, rendition: Some(_), .. } if *path == s(&fx.root.join("wide-b.png"))),
        "{shown:?}"
    );
}

/// A picture the preview lets go of leaves GPUI's atlas, not only its
/// asset cache: hidden (not drawn itself), the workspace's draw drops all
/// but the last few.
#[gpui_kit::test]
fn a_hidden_previews_picture_leaves_the_atlas(cx: &mut TestAppContext) {
    use explorer_gpui::ui::preview::picture::PreviewPicture;
    let fx = fixture(cx);
    for i in 0..5 {
        image::RgbaImage::new(4, 4)
            .save(fx.root.join(format!("q{i}.png")))
            .unwrap();
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    let images: Vec<_> = (0..5)
        .map(|i| {
            select(cx, &fx, &format!("q{i}"));
            let path = s(&fx.root.join(format!("q{i}.png")));
            cx.update(|cx| cx.fetch_asset::<PreviewPicture>(&path))
                .expect("loaded")
                .expect("decoded")
        })
        .collect();
    let kept = |cx: &mut TestAppContext| -> Vec<bool> {
        with_window(cx, &fx, |w, _| {
            (images.iter().map(|i| w.has_image_atlas_entry(i))).collect()
        })
    };
    assert_eq!(kept(cx), [true; 5]);
    keys(cx, &fx, "space");
    settle(cx, &fx);
    // Typing a name passes q0 each time, so q1 is the one seen longest ago.
    assert_eq!(kept(cx), [true, false, true, true, true]);
}

/// A slow next image keeps the previous one in place for 150ms, then shows
/// the spinner alone where it was (#2308), and shows "—" for Pixels rather than the held
/// image's size; the spinner goes when the image lands.
#[gpui_kit::test]
fn a_slow_next_image_keeps_the_previous_one_until_a_late_spinner(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let held = HeldLoads::install(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "pic2");
    let before = preview(cx, &fx, |p| p.image_source().map(str::to_string));
    let image = bounds(cx, &fx, "preview-image");
    let area = bounds(cx, &fx, "preview-checker");
    held.hold(true);
    cx.simulate_keystrokes(fx.handle, "up");
    frame(cx, &fx);
    assert_eq!(
        preview(cx, &fx, |p| p.subject().map(|s| s.name.clone())),
        Some("pic1.png".into())
    );
    assert!(preview(cx, &fx, |p| p.is_loading()));
    assert_eq!(
        preview(cx, &fx, |p| p.image_source().map(str::to_string)),
        before,
        "the previous image stays"
    );
    assert_eq!(bounds(cx, &fx, "preview-image"), image, "in place");
    assert_eq!(pixels_row(cx, &fx).as_deref(), Some("\u{2014}"));
    assert!(!shown(cx, &fx, "preview-loading"), "no spinner yet");
    cx.executor().advance_clock(Duration::from_millis(149));
    frame(cx, &fx);
    assert!(
        !shown(cx, &fx, "preview-loading"),
        "a quick load never flashes one"
    );
    cx.executor().advance_clock(Duration::from_millis(1));
    frame(cx, &fx);
    assert!(shown(cx, &fx, "preview-loading"), "the spinner after 150ms");
    let spinner = bounds(cx, &fx, "preview-loading");
    assert!(
        (spinner.center().x - area.center().x).abs() < px(1.)
            && (spinner.center().y - area.center().y).abs() < px(1.),
        "centred where the picture was: {spinner:?} in {area:?}"
    );
    assert!(
        !shown(cx, &fx, "preview-image"),
        "never over the previous image"
    );

    held.hold(false);
    held.release();
    settle(cx, &fx);
    assert!(!shown(cx, &fx, "preview-loading"));
    assert!(preview(cx, &fx, |p| p
        .image_source()
        .is_some_and(|s| s.ends_with("pic1.png"))));
    assert_eq!(pixels_row(cx, &fx).as_deref(), Some("1500 \u{d7} 1000"));
}

/// The first image after a text file: nothing drawn while it loads, the
/// Pixels row reserved with "—", the spinner alone after 150ms.
#[gpui_kit::test]
fn a_pending_first_image_reserves_pixels_and_shows_a_late_spinner(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let held = HeldLoads::install(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "no");
    held.hold(true);
    select_without_waiting(cx, &fx, "pic2");
    assert!(preview(cx, &fx, |p| p.is_loading()));
    assert!(!shown(cx, &fx, "preview-image"), "the text is not kept");
    assert_eq!(pixels_row(cx, &fx).as_deref(), Some("\u{2014}"));
    assert!(!shown(cx, &fx, "preview-loading"));
    cx.executor().advance_clock(Duration::from_millis(150));
    frame(cx, &fx);
    assert!(shown(cx, &fx, "preview-loading"));
    held.hold(false);
    held.release();
    settle(cx, &fx);
    assert!(!shown(cx, &fx, "preview-loading"));
    assert_eq!(pixels_row(cx, &fx).as_deref(), Some("4 \u{d7} 5"));
    // Text never keeps the image or its Pixels row.
    select(cx, &fx, "no");
    assert!(!shown(cx, &fx, "preview-image"));
    assert_eq!(pixels_row(cx, &fx), None);
}

/// Type-ahead without waiting for the preview: each keystroke runs, the
/// burst lapses (its timer), and held loads stay held.
fn select_without_waiting(cx: &mut TestAppContext, fx: &Fixture, prefix: &str) {
    let strokes: Vec<String> = prefix.chars().map(String::from).collect();
    cx.simulate_keystrokes(fx.handle, &strokes.join(" "));
    frame(cx, fx);
}

/// An image that cannot be read replaces the previous one with the error,
/// and has no Pixels row.
#[gpui_kit::test]
fn an_unreadable_next_image_gives_way_to_the_error(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("pic3.png"), b"not a png").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "pic2");
    assert!(shown(cx, &fx, "preview-image"));
    select(cx, &fx, "pic3");
    assert!(labelled(cx, &fx, "Cannot preview image"));
    assert!(!shown(cx, &fx, "preview-image"));
    assert_eq!(pixels_row(cx, &fx), None);
}

// ── Info and image in each dock (`preview-info-vertical-dock.spec.ts`,
// `preview-image-stable-info.spec.ts`) ───────────────────────────────────

/// The info and the picture share the dock: in a top or bottom dock the
/// info sits beside the header and the picture follows right after it,
/// inside the dock (a usable picture even at the 240px default); the right
/// dock keeps the picture above the info, within its width.
#[gpui_kit::test]
fn info_and_picture_share_each_dock(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    for (dock, size) in [
        (Dock::Bottom, 480.),
        (Dock::Top, 480.),
        (Dock::Bottom, 240.),
        (Dock::Top, 240.),
        (Dock::Right, 420.),
    ] {
        update_settings(cx, &fx, |s| {
            s.preview_pane_height = size;
            s.preview_pane_width = size;
        });
        run(cx, &fx, dock.command());
        select(cx, &fx, "pic1");
        let at = format!("{dock:?} {size}");
        let pane = bounds(cx, &fx, "preview-pane");
        let header = bounds(cx, &fx, "preview-filename");
        let info = bounds(cx, &fx, "preview-info");
        let image = bounds(cx, &fx, "preview-image");
        assert!(
            image.size.height > px(0.) && image.size.width > px(0.),
            "{at}"
        );
        assert!(
            image.bottom() <= pane.bottom() + px(0.5),
            "{at}: {image:?} in {pane:?}"
        );
        assert!(image.right() <= pane.right() + px(0.5), "{at}");
        if dock == Dock::Right {
            assert!(image.bottom() <= info.top(), "{at}: picture above the info");
            assert!(image.top() >= pane.top(), "{at}");
        } else {
            assert!(info.left() > header.left(), "{at}: info beside the header");
            // One grid row ("header info"): the header centred in the info's span.
            let centre = header.center().y;
            assert!(
                centre > info.top() && centre < info.bottom(),
                "{at}: one row: {info:?} {header:?}"
            );
            let chrome = header.bottom().max(info.bottom());
            assert!(image.top() >= chrome, "{at}: {image:?} under {chrome:?}");
            assert!(
                image.top() - chrome <= px(32.),
                "{at}: no dead space ({image:?} after {chrome:?})"
            );
            assert!(image.size.height >= px(48.), "{at}: a usable picture");
        }
    }
}

/// PIX-2(p): a top or bottom dock's grid (`fit-content(max(65%, 100% -
/// 16rem)) minmax(0, 1fr)`): the info column takes the rest of the row,
/// each row's label at its start and value at its end (`.info-row {
/// justify-content: space-between }` survives the vertical rule), as the
/// WebView's preview-top capture draws Size at x~304 and 62.6 KB ending at
/// x~1584 of 1600, 12px in; the header column's rule runs on under it.
#[gpui_kit::test]
fn a_horizontal_docks_info_spreads_labels_left_and_values_right(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    for dock in [Dock::Bottom, Dock::Top] {
        run(cx, &fx, dock.command());
        select(cx, &fx, "pic1");
        let pane = bounds(cx, &fx, "preview-pane");
        let column = bounds(cx, &fx, "preview-info");
        let name = bounds(cx, &fx, "preview-filename");
        let row = bounds(cx, &fx, "preview-info-Size");
        let label = bounds(cx, &fx, "preview-info-label-Size");
        let size = info(cx, &fx)
            .into_iter()
            .find(|(l, _)| l == "Size")
            .expect("a Size row")
            .1;
        let value = with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| {
                    t.visible()
                        && t.text() == size.as_str()
                        && t.path().contains(&gpui_kit::ElementId::from(
                            gpui_kit::SharedString::from("preview-info-Size"),
                        ))
                })
                .map(|t| t.bounds())
        })
        .expect("the size drawn");
        assert!(
            (column.right() - pane.right()).abs() <= px(0.5),
            "{dock:?}: the info reaches the pane's end: {column:?} {pane:?}"
        );
        assert!(
            (label.left() - column.left() - px(12.)).abs() <= px(0.5),
            "{dock:?}: the label 12px into its column: {label:?} {column:?}"
        );
        assert!(
            (value.right() - (pane.right() - px(12.))).abs() <= px(1.),
            "{dock:?}: the value ends 12px in: {value:?} {pane:?}"
        );
        assert!(
            value.left() - label.right() > pane.size.width / 4.,
            "{dock:?}: label and value apart: {label:?} {value:?} in {row:?}"
        );
        assert!(column.left() >= name.right(), "{dock:?}: beside the name");
        let at = format!("info row, {dock:?}");
        common::layout::assert_clean(&preview_surface(cx, &fx, &at), &at);
    }
}

/// PIX-2(p): `.preview-type-badge` is an `inline-flex` pill with no
/// `nowrap`: in the narrowest right dock (preview-right-minimum-zoom150)
/// the WebView wraps MARKDOWN DOCUMENT (preview-pdf-minimal: ADOBE
/// ACROBAT DOCUMENT) onto two lines inside the pane, where the shell
/// clipped one line at the pane's edge.
#[gpui_kit::test]
fn a_narrow_docks_type_badge_wraps_inside_the_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("report.pdf"), "%PDF-1.4").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    update_settings(cx, &fx, |s| {
        s.preview_pane_width = 1.;
        s.zoom_level = 150.;
    });
    show_preview(cx, &fx);
    run(cx, &fx, Dock::Right.command());
    select(cx, &fx, "report");
    let pane = bounds(cx, &fx, "preview-pane");
    let badge = bounds(cx, &fx, "preview-type");
    let inset = 16. * 1.5;
    assert!(
        badge.right() <= pane.right() - px(inset) + px(0.5),
        "inside the pane's inset: {badge:?} {pane:?}"
    );
    // 10px type on `line-height: 1` and 3px padding: 24px a line at 150%.
    assert!(
        f32::from(badge.size.height) > 1.5 * 24.,
        "two lines: {badge:?} in {pane:?}"
    );
}

/// The picture's rect depends only on its shape and the dock: images of one
/// shape share it, whatever their info says (sizes, pixels).
#[gpui_kit::test]
fn same_shape_images_share_one_rect_in_the_right_dock(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    image::RgbaImage::from_pixel(3000, 2000, image::Rgba([200, 30, 30, 255]))
        .save(fx.root.join("pic0.png"))
        .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    update_settings(cx, &fx, |s| s.preview_pane_width = 380.);
    show_preview(cx, &fx);
    select(cx, &fx, "pic1");
    let small = (bounds(cx, &fx, "preview-image"), info(cx, &fx));
    select(cx, &fx, "pic0");
    let large = (bounds(cx, &fx, "preview-image"), info(cx, &fx));
    assert_ne!(small.1, large.1, "the info differs");
    assert_eq!(small.0, large.0, "the picture does not move");
}

// ── Containment (`preview-containment.spec.ts`) ─────────────────────────

const LONG_NAME: &str =
    "an-extremely-long-file-name-that-keeps-going-without-any-natural-break-point-at-all.txt";
const LONG_CHILD: &str =
    "a-child-folder-whose-name-is-far-wider-than-any-preview-dock-could-ever-be";

/// The spec's formats, by the type-ahead prefix that selects each.
const FORMATS: [&str; 11] = [
    "longl", "unb", "mark", "tab", "wid", "tal", "nes", "aver", "bl", "pic1", "movie",
];

fn containment_fixture(cx: &mut TestAppContext) -> Fixture {
    use explorer_gpui::domain::video_player::{Probe, VideoStream};
    use explorer_gpui::model::video::testing::{FakeDecoder, FakeMedia};
    let fx = fixture_with(cx, |state| {
        let decoder = FakeDecoder::default();
        // A 1920x1080 video with sound: far wider than any dock.
        decoder.add(
            "movie.webm",
            FakeMedia::colors(Probe {
                duration: 6.0,
                video: Some(VideoStream {
                    width: 1920,
                    height: 1080,
                    fps: 10.0,
                }),
                audio: true,
            }),
        );
        state.video_decoder = Some(Arc::new(decoder));
    });
    let r = &fx.root;
    fs::write(
        r.join("movie.webm"),
        include_bytes!("../../../../../src/lib/api/fixtures/video-preview.webm"),
    )
    .unwrap();
    fs::write(
        r.join("longline.ts"),
        format!("export const unbroken = \"{}\";\n", "x".repeat(600)),
    )
    .unwrap();
    fs::write(r.join("unbroken.txt"), "x".repeat(2000)).unwrap();
    let row = (1..=16)
        .map(|i| format!("cell value {i}"))
        .collect::<Vec<_>>()
        .join(" | ");
    fs::write(
        r.join("markdown-wide.md"),
        format!(
            "---\ntitle: A title long enough to wrap in a narrow dock\ntags: [one, two, three]\n---\n# Heading\n\n| {head} |\n|{sep}|\n| {row} |\n\n```\nconst wide = \"{wide}\";\n```\n",
            head = (1..=16).map(|i| format!("h{i}")).collect::<Vec<_>>().join(" | "),
            sep = vec!["---"; 16].join("|"),
            wide = "y".repeat(300),
        ),
    )
    .unwrap();
    let header = (1..=16)
        .map(|i| format!("column{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let line = (1..=16)
        .map(|i| format!("value{i}"))
        .collect::<Vec<_>>()
        .join(",");
    fs::write(r.join("table.csv"), format!("{header}\n{line}\n{line}\n")).unwrap();
    image::RgbaImage::new(4000, 300)
        .save(r.join("wide.png"))
        .unwrap();
    image::RgbaImage::new(300, 4000)
        .save(r.join("tall.png"))
        .unwrap();
    fs::create_dir_all(r.join("nested").join(LONG_CHILD)).unwrap();
    fs::write(r.join("nested/short.txt"), "short content").unwrap();
    fs::write(r.join(format!("aver{LONG_NAME}")), "short content").unwrap();
    fx.watcher.changed(r);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    fx
}

fn preview_surface(cx: &mut TestAppContext, fx: &Fixture, at: &str) -> common::layout::Surface {
    let pane = common::layout::Rect::of(bounds(cx, fx, "preview-pane"));
    with_window(cx, fx, |w, _| common::layout::preview_surface(w, pane, at))
}

/// Every format stays inside the dock and the window, in each dock at its
/// default and minimum size, at 80/100/150% zoom, in a split window: the
/// content keeps at least two lines, the info a readable width, nothing
/// spills out of its region, and frontmatter values keep a usable column.
#[gpui_kit::test]
fn every_format_is_contained_in_each_dock_size_and_zoom(cx: &mut TestAppContext) {
    use common::layout;
    let fx = containment_fixture(cx);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(1100.), px(720.)));
    settle(cx, &fx);
    run(cx, &fx, CommandId::SplitRight);
    show_preview(cx, &fx);
    let window = with_window(cx, &fx, |w, _| w.viewport_size());
    for dock in [Dock::Right, Dock::Bottom, Dock::Top] {
        for (size_name, width, height) in [("default", 0., 0.), ("minimum", 160., 120.)] {
            for zoom in [80u32, 100, 150] {
                update_settings(cx, &fx, |s| {
                    s.zoom_level = f64::from(zoom);
                    s.preview_pane_width = width;
                    s.preview_pane_height = height;
                });
                run(cx, &fx, dock.command());
                let z = zoom as f32 / 100.;
                for format in FORMATS {
                    select(cx, &fx, format);
                    let at = format!("{format} in a {size_name} {dock:?} dock at {zoom}%");
                    let pane = bounds(cx, &fx, "preview-pane");
                    assert!(
                        pane.right() <= window.width + px(1.)
                            && pane.bottom() <= window.height + px(1.),
                        "{at}: pane {pane:?} in {window:?}"
                    );
                    let content = bounds(cx, &fx, "preview-content");
                    assert!(
                        content.size.height >= px(40. * z - 1.),
                        "{at}: two lines of content ({content:?})"
                    );
                    let info = bounds(cx, &fx, "preview-info");
                    assert!(
                        info.size.width >= px(96. * z - 1.),
                        "{at}: readable metadata ({info:?})"
                    );
                    if format == "mark" {
                        let row = with_window(cx, &fx, |w, _| {
                            w.find(("preview-property", 0usize)).bounds()
                        });
                        let value = with_window(cx, &fx, |w, _| {
                            w.find(("preview-property-value", 0usize)).bounds()
                        });
                        assert!(
                            value.size.width >= (row.size.width * 0.9).min(px(96. * z)) - px(1.),
                            "{at}: a usable value column ({value:?} in {row:?})"
                        );
                    }
                    if format == "movie" {
                        let stage = with_window(cx, &fx, |w, _| w.find("video-picture").bounds());
                        assert!(
                            stage.right() <= pane.right() + px(1.),
                            "{at}: the video's picture stays in its dock ({stage:?} in {pane:?})"
                        );
                    }
                    layout::assert_clean(&preview_surface(cx, &fx, &at), &at);
                }
            }
        }
    }
}

/// `@container preview-markdown (width < 202px)`: side by side in the
/// default right dock (at 100% and 150%), stacked in the minimum one.
#[gpui_kit::test]
fn frontmatter_sits_side_by_side_by_default_and_stacks_in_the_minimum_dock(
    cx: &mut TestAppContext,
) {
    let fx = containment_fixture(cx);
    show_preview(cx, &fx);
    for (width, zoom, stacked) in [(0., 100, false), (0., 150, false), (160., 100, true)] {
        update_settings(cx, &fx, |s| {
            s.zoom_level = f64::from(zoom);
            s.preview_pane_width = width;
        });
        select(cx, &fx, "mark");
        let key = with_window(cx, &fx, |w, _| {
            w.find(("preview-property-key", 0usize)).bounds()
        });
        let value = with_window(cx, &fx, |w, _| {
            w.find(("preview-property-value", 0usize)).bounds()
        });
        let at = format!("{width} right dock at {zoom}%");
        if stacked {
            assert!(
                value.top() >= key.bottom() - px(1.),
                "{at}: stacked {key:?} {value:?}"
            );
        } else {
            assert!(
                value.left() >= key.right() && value.top() < key.bottom(),
                "{at}: side by side {key:?} {value:?}"
            );
            // `minmax(76px, 0.38fr) minmax(0, 1fr)`.
            let z = zoom as f32 / 100.;
            let shares = (key.size.width + value.size.width) * (0.38 / 1.38);
            assert!(
                (key.size.width - shares.max(px(76. * z))).abs() <= px(1.),
                "{at}: key column {key:?} beside {value:?}"
            );
        }
    }
}

// ── Resize contract (`preview-resize-contract.spec.ts`, native
// `preview-resize.spec.ts`) ──────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum Dock {
    Right,
    Top,
    Bottom,
}

impl Dock {
    fn command(self) -> CommandId {
        match self {
            Dock::Right => CommandId::PreviewPanePositionRight,
            Dock::Top => CommandId::PreviewPanePositionTop,
            Dock::Bottom => CommandId::PreviewPanePositionBottom,
        }
    }

    /// The pointer travel, in window pixels, that grows the dock by `by`.
    fn grow(self, from: Point<gpui_kit::Pixels>, by: f32) -> Point<gpui_kit::Pixels> {
        match self {
            Dock::Right => point(from.x - px(by), from.y),
            Dock::Top => point(from.x, from.y + px(by)),
            Dock::Bottom => point(from.x, from.y - px(by)),
        }
    }

    fn default_size(self) -> f32 {
        if self == Dock::Right {
            280.
        } else {
            240.
        }
    }
}

fn update_settings(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut explorer_gpui::domain::settings::Settings),
) {
    cx.update(|cx| AppState::update_settings(cx, f));
    settle(cx, fx);
}

/// `(previewPaneWidth, previewPaneHeight)` as stored.
fn stored_sizes(cx: &mut TestAppContext, fx: &Fixture) -> (f32, f32) {
    fx.ws.read_with(cx, |_, cx| {
        let s = &AppState::get(cx).settings;
        (s.preview_pane_width, s.preview_pane_height)
    })
}

/// The dock's size on screen along its resize axis, in window pixels.
fn dock_len(cx: &mut TestAppContext, fx: &Fixture, dock: Dock) -> f32 {
    let b = bounds(cx, fx, "preview-dock");
    f32::from(if dock == Dock::Right {
        b.size.width
    } else {
        b.size.height
    })
}

fn handle_centre(cx: &mut TestAppContext, fx: &Fixture) -> Point<gpui_kit::Pixels> {
    bounds(cx, fx, "preview-resize").center()
}

/// The preview docked at `dock` with `notes.txt` shown, sizes at their
/// defaults, at `zoom` percent.
fn docked(cx: &mut TestAppContext, fx: &Fixture, dock: Dock, zoom: u32) {
    update_settings(cx, fx, |s| {
        s.zoom_level = f64::from(zoom);
        s.preview_pane_width = 0.;
        s.preview_pane_height = 0.;
    });
    run(cx, fx, dock.command());
    if !shown(cx, fx, "preview-pane") {
        run(cx, fx, CommandId::TogglePreviewPane);
    }
    select(cx, fx, "no");
    assert_eq!(selected_name(cx, fx), ["notes.txt"]);
}

/// #2671: the strip that resizes the preview hangs out over its edge, so it
/// is easier to hit and covers no more of the preview than it did.
#[gpui_kit::test]
fn the_resize_strip_can_be_grabbed_outside_the_dock(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for dock in [Dock::Right, Dock::Bottom, Dock::Top] {
        docked(cx, &fx, dock, 100);
        let strip = bounds(cx, &fx, "preview-resize");
        let edge = bounds(cx, &fx, "preview-dock");
        let (outside, inside) = match dock {
            Dock::Right => (edge.left() - strip.left(), strip.right() - edge.left()),
            Dock::Bottom => (edge.top() - strip.top(), strip.bottom() - edge.top()),
            Dock::Top => (strip.bottom() - edge.bottom(), edge.bottom() - strip.top()),
        };
        assert!(outside >= px(4.) && inside <= px(5.), "{outside} {inside}");
        let before = dock_len(cx, &fx, dock);
        let at = match dock {
            Dock::Right => point(edge.left() - px(3.), edge.center().y),
            Dock::Bottom => point(edge.center().x, edge.top() - px(3.)),
            Dock::Top => point(edge.center().x, edge.bottom() + px(3.)),
        };
        input(cx, &fx, mouse_down(at));
        pointer_to(cx, &fx, dock.grow(at, 40.));
        assert_eq!(dock_len(cx, &fx, dock), before + 40.);
        let end = dock.grow(at, 40.);
        input(cx, &fx, mouse_up(end));
        settle(cx, &fx);
    }
}

/// Presses the separator and moves the pointer so the dock grows by `by`
/// window pixels, without releasing. Returns the press point.
fn press_and_grow(
    cx: &mut TestAppContext,
    fx: &Fixture,
    dock: Dock,
    by: f32,
) -> Point<gpui_kit::Pixels> {
    let at = handle_centre(cx, fx);
    input(cx, fx, mouse_down(at));
    pointer_to(cx, fx, dock.grow(at, by));
    at
}

fn focus_separator(cx: &mut TestAppContext, fx: &Fixture) {
    let preview = fx.ws.read_with(cx, |ws, _| ws.preview().clone());
    with_window(cx, fx, |w, cx| {
        preview.update(cx, |p, cx| p.focus_separator(w, cx))
    });
    settle(cx, fx);
}

/// A window blur (the test window starts inactive, so it is activated
/// first).
fn blur(cx: &mut TestAppContext, fx: &Fixture) {
    with_window(cx, fx, |w, _| w.activate_window());
    settle(cx, fx);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, fx);
}

/// Moves the pressed pointer to `to`. GPUI starts a drag on the first move
/// past its threshold and reports moves from the next one, so a pointer
/// stream delivers each position more than once; the gesture reads only
/// the travel from the press.
fn pointer_to(cx: &mut TestAppContext, fx: &Fixture, to: Point<gpui_kit::Pixels>) {
    for _ in 0..2 {
        input(cx, fx, mouse_move(to, Some(gpui_kit::MouseButton::Left)));
    }
}

#[gpui_kit::test]
fn a_dock_drag_follows_the_pointer_at_zoom_and_is_saved_once_released(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    for dock in [Dock::Right, Dock::Top, Dock::Bottom] {
        for zoom in [80u32, 150] {
            let scale = zoom as f32 / 100.;
            docked(cx, &fx, dock, zoom);
            let initial = dock_len(cx, &fx, dock);
            assert!(
                (initial - dock.default_size() * scale).abs() < 1.,
                "{dock:?} at {zoom}%: {initial}"
            );
            let at = handle_centre(cx, &fx);
            input(cx, &fx, mouse_down(at));
            for delta in [30., 60.] {
                pointer_to(cx, &fx, dock.grow(at, delta));
                let grown = dock_len(cx, &fx, dock) - initial;
                assert!(
                    (grown - delta).abs() < 1.,
                    "{dock:?} at {zoom}% follows the pointer: {grown} for {delta}"
                );
                assert_eq!(
                    stored_sizes(cx, &fx),
                    (0., 0.),
                    "nothing is saved mid-drag ({dock:?} at {zoom}%)"
                );
            }
            input(cx, &fx, mouse_up(dock.grow(at, 60.)));
            let expected = dock.default_size() + 60. / scale;
            let (w, h) = stored_sizes(cx, &fx);
            let (saved, other) = if dock == Dock::Right { (w, h) } else { (h, w) };
            assert!(
                (saved - expected).abs() < 0.01,
                "{dock:?} at {zoom}% saves design pixels once: {saved} vs {expected}"
            );
            assert_eq!(other, 0., "the other dimension is untouched");
            assert!(
                (dock_len(cx, &fx, dock) - (initial + 60.)).abs() < 1.,
                "the saved size shows"
            );
        }
    }
}

#[gpui_kit::test]
fn the_separator_steps_with_its_docks_keys_and_jumps_to_the_bounds(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    for (dock, grow, shrink) in [
        (Dock::Right, "left", "right"),
        (Dock::Top, "down", "up"),
        (Dock::Bottom, "up", "down"),
    ] {
        docked(cx, &fx, dock, 100);
        let saved = |cx: &mut TestAppContext| {
            let (w, h) = stored_sizes(cx, &fx);
            if dock == Dock::Right {
                w
            } else {
                h
            }
        };
        // A press without movement saves nothing; the keyboard reaches the
        // separator as the spec's `handle.focus()` does.
        let at = handle_centre(cx, &fx);
        input(cx, &fx, mouse_down(at));
        input(cx, &fx, mouse_up(at));
        assert_eq!(stored_sizes(cx, &fx), (0., 0.));
        focus_separator(cx, &fx);
        keys(cx, &fx, grow);
        let expected = dock.default_size() + 10.;
        assert_eq!(saved(cx), expected, "{dock:?}: {grow} grows the dock");
        assert!((dock_len(cx, &fx, dock) - expected).abs() < 1.);
        keys(cx, &fx, shrink);
        assert_eq!(
            saved(cx),
            dock.default_size(),
            "{dock:?}: {shrink} shrinks it"
        );
        keys(cx, &fx, "home");
        assert_eq!(saved(cx), if dock == Dock::Right { 160. } else { 120. });
        keys(cx, &fx, "end");
        assert_eq!(saved(cx), 600.);
        assert_eq!(
            selected_name(cx, &fx),
            ["notes.txt"],
            "the separator's keys never reach the file list"
        );
    }
}

#[gpui_kit::test]
fn a_window_blur_ends_the_drag_where_it_was(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    docked(cx, &fx, Dock::Right, 100);
    // Before any movement: nothing to save, and later movement is ignored.
    let at = handle_centre(cx, &fx);
    input(cx, &fx, mouse_down(at));
    blur(cx, &fx);
    pointer_to(cx, &fx, Dock::Right.grow(at, 60.));
    input(cx, &fx, mouse_up(Dock::Right.grow(at, 60.)));
    assert_eq!(stored_sizes(cx, &fx), (0., 0.));
    assert!((dock_len(cx, &fx, Dock::Right) - 280.).abs() < 1.);
    // After movement: the published draft is saved, later input ignored.
    let at = press_and_grow(cx, &fx, Dock::Right, 30.);
    blur(cx, &fx);
    assert_eq!(stored_sizes(cx, &fx), (310., 0.));
    pointer_to(cx, &fx, Dock::Right.grow(at, 90.));
    input(cx, &fx, mouse_up(Dock::Right.grow(at, 90.)));
    assert_eq!(stored_sizes(cx, &fx), (310., 0.));
    assert!((dock_len(cx, &fx, Dock::Right) - 310.).abs() < 1.);
}

/// `use-resize-owner.svelte.ts` `move`: a move with the button no longer
/// held (its release was missed, outside the window) ends the drag where
/// it was; later movement changes nothing.
#[gpui_kit::test]
fn a_move_without_the_button_ends_the_drag_where_it_was(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    docked(cx, &fx, Dock::Right, 100);
    let at = press_and_grow(cx, &fx, Dock::Right, 30.);
    assert!(fx.ws.read_with(cx, |ws, cx| ws
        .preview()
        .read(cx)
        .is_resizing(&AppState::get(cx).settings)));
    input(cx, &fx, mouse_move(Dock::Right.grow(at, 60.), None));
    settle(cx, &fx);
    assert!(!fx.ws.read_with(cx, |ws, cx| ws
        .preview()
        .read(cx)
        .is_resizing(&AppState::get(cx).settings)));
    assert_eq!(stored_sizes(cx, &fx), (310., 0.), "saved where it was");
    pointer_to(cx, &fx, Dock::Right.grow(at, 90.));
    input(cx, &fx, mouse_up(Dock::Right.grow(at, 90.)));
    assert_eq!(stored_sizes(cx, &fx), (310., 0.));
    assert!((dock_len(cx, &fx, Dock::Right) - 310.).abs() < 1.);
}

/// The separator's press does not take the keyboard (`startResize`
/// prevents the pointerdown's default, so the browser leaves focus where
/// it was): after resizing, the arrows still move the selection, in every
/// dock.
/// NV2-PR1-1: the dock's separator is a Tab stop
/// (`ResizeHandle.svelte`, `tabindex="0"`): Tab reaches it from the list,
/// where it draws `:focus-visible`'s ring on its strip inside the dock and
/// its arrows step the dock; a pointer press elsewhere ends the ring.
#[gpui_kit::test]
fn tab_reaches_the_separator_with_its_ring(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    with_window(cx, &fx, |w, _| w.activate_window());
    for dock in [Dock::Right, Dock::Top, Dock::Bottom] {
        // The keyboard on the list (the press below left it on the
        // separator).
        let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
        with_window(cx, &fx, |w, cx| {
            pane.read(cx).focus_handle_ref().clone().focus(w, cx)
        });
        docked(cx, &fx, dock, 100);
        let ring = |cx: &mut TestAppContext| {
            with_window(cx, &fx, |w, _| {
                w.try_find("resize-focus-ring").map(|e| e.bounds())
            })
        };
        assert!(ring(cx).is_none(), "{dock:?}: no ring at rest");
        let mut reached = None;
        for _ in 0..40 {
            keys(cx, &fx, "tab");
            if let Some(r) = ring(cx) {
                reached = Some(r);
                break;
            }
        }
        let ring_box =
            reached.unwrap_or_else(|| panic!("{dock:?}: Tab never reached the separator"));
        let frame = with_window(cx, &fx, |w, _| w.find("preview-pane").bounds());
        let (along, across) = if dock == Dock::Right {
            (ring_box.size.height, ring_box.size.width)
        } else {
            (ring_box.size.width, ring_box.size.height)
        };
        let span = if dock == Dock::Right {
            frame.size.height
        } else {
            frame.size.width
        };
        assert!(
            (along - span).abs() <= px(1.),
            "{dock:?}: the ring runs the edge"
        );
        assert!(
            (across - px(7.)).abs() <= px(0.5),
            "{dock:?}: the strip inside the dock"
        );
        let before = stored_sizes(cx, &fx);
        keys(
            cx,
            &fx,
            match dock {
                Dock::Right => "left",
                Dock::Top => "down",
                Dock::Bottom => "up",
            },
        );
        assert_ne!(
            stored_sizes(cx, &fx),
            before,
            "{dock:?}: its arrow steps the dock"
        );
        assert_eq!(
            selected_name(cx, &fx),
            ["notes.txt"],
            "{dock:?}: not the list's"
        );
        let at = handle_centre(cx, &fx);
        input(cx, &fx, mouse_down(at));
        input(cx, &fx, mouse_up(at));
        assert!(
            ring(cx).is_none(),
            "{dock:?}: a pointer press ends the ring"
        );
    }
}

#[gpui_kit::test]
fn pressing_the_separator_leaves_the_keyboard_where_it_was(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    for dock in [Dock::Right, Dock::Top, Dock::Bottom] {
        docked(cx, &fx, dock, 100);
        let at = handle_centre(cx, &fx);
        input(cx, &fx, mouse_down(at));
        input(cx, &fx, mouse_up(at));
        let at = press_and_grow(cx, &fx, dock, 20.);
        input(cx, &fx, mouse_up(dock.grow(at, 20.)));
        let saved = stored_sizes(cx, &fx);
        keys(cx, &fx, "down");
        assert_eq!(
            selected_name(cx, &fx),
            ["pic1.png"],
            "{dock:?}: the list has the keys"
        );
        assert_eq!(
            stored_sizes(cx, &fx),
            saved,
            "{dock:?}: the dock did not step"
        );
    }
}

#[gpui_kit::test]
fn a_window_resize_or_zoom_change_ends_the_drag_where_it_was(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    docked(cx, &fx, Dock::Right, 100);
    let at = press_and_grow(cx, &fx, Dock::Right, 30.);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(1150.), px(780.)));
    settle(cx, &fx);
    assert_eq!(
        stored_sizes(cx, &fx),
        (310., 0.),
        "a resize saves the draft"
    );
    pointer_to(cx, &fx, Dock::Right.grow(at, 80.));
    input(cx, &fx, mouse_up(Dock::Right.grow(at, 80.)));
    assert_eq!(stored_sizes(cx, &fx), (310., 0.), "and ignores later input");

    let at = press_and_grow(cx, &fx, Dock::Right, 20.);
    update_settings(cx, &fx, |s| s.zoom_level = 150.0);
    assert_eq!(
        stored_sizes(cx, &fx),
        (330., 0.),
        "a zoom change saves the draft"
    );
    pointer_to(cx, &fx, Dock::Right.grow(at, 80.));
    input(cx, &fx, mouse_up(Dock::Right.grow(at, 80.)));
    assert_eq!(stored_sizes(cx, &fx), (330., 0.));
    assert!((dock_len(cx, &fx, Dock::Right) - 330. * 1.5).abs() < 1.);
}

#[gpui_kit::test]
fn an_unrelated_list_scroll_does_not_end_a_top_dock_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    docked(cx, &fx, Dock::Top, 100);
    let initial = dock_len(cx, &fx, Dock::Top);
    let at = press_and_grow(cx, &fx, Dock::Top, 30.);
    let list = bounds(cx, &fx, "pane-1").center();
    input(cx, &fx, scroll(list, -40., Default::default()));
    pointer_to(cx, &fx, Dock::Top.grow(at, 60.));
    assert!((dock_len(cx, &fx, Dock::Top) - initial - 60.).abs() < 1.);
    assert_eq!(stored_sizes(cx, &fx), (0., 0.));
    input(cx, &fx, mouse_up(Dock::Top.grow(at, 60.)));
    assert_eq!(stored_sizes(cx, &fx), (0., 300.));
}

#[gpui_kit::test]
fn switching_the_dock_mid_drag_discards_the_draft(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    for (from, to) in [
        (Dock::Top, Dock::Bottom),
        (Dock::Right, Dock::Bottom),
        (Dock::Top, Dock::Right),
    ] {
        docked(cx, &fx, from, 100);
        let at = press_and_grow(cx, &fx, from, 30.);
        assert!(
            (dock_len(cx, &fx, from) - from.default_size() - 30.).abs() < 1.,
            "{from:?} draft shows"
        );
        run(cx, &fx, to.command());
        assert!(
            (dock_len(cx, &fx, to) - to.default_size()).abs() < 1.,
            "{from:?} → {to:?}: the new edge shows its own size"
        );
        pointer_to(cx, &fx, point(at.x - px(80.), at.y + px(80.)));
        input(cx, &fx, mouse_up(point(at.x - px(80.), at.y + px(80.))));
        assert_eq!(
            stored_sizes(cx, &fx),
            (0., 0.),
            "{from:?} → {to:?}: neither dimension takes the draft"
        );
        assert!((dock_len(cx, &fx, to) - to.default_size()).abs() < 1.);
        assert!(matches!(content(cx, &fx), PreviewContent::Text { .. }));
    }
}

#[gpui_kit::test]
fn an_external_size_change_wins_over_the_draft(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    for (initial, external) in [(280., 0.), (0., 280.)] {
        docked(cx, &fx, Dock::Right, 100);
        update_settings(cx, &fx, |s| s.preview_pane_width = initial);
        let at = press_and_grow(cx, &fx, Dock::Right, 30.);
        assert!((dock_len(cx, &fx, Dock::Right) - 310.).abs() < 1.);
        update_settings(cx, &fx, |s| s.preview_pane_width = external);
        pointer_to(cx, &fx, Dock::Right.grow(at, 80.));
        input(cx, &fx, mouse_up(Dock::Right.grow(at, 80.)));
        assert_eq!(stored_sizes(cx, &fx).0, external, "{initial} → {external}");
        assert!((dock_len(cx, &fx, Dock::Right) - 280.).abs() < 1.);
    }
}

#[gpui_kit::test]
fn double_clicking_the_separator_is_not_the_fullscreen_gesture(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    docked(cx, &fx, Dock::Right, 100);
    with_window(cx, &fx, |w, cx| w.double_click("preview-resize", cx));
    settle(cx, &fx);
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()));
    assert_eq!(stored_sizes(cx, &fx), (0., 0.));
}

#[gpui_kit::test]
fn fullscreen_ends_the_drag_and_shows_no_separator(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    docked(cx, &fx, Dock::Right, 100);
    let at = press_and_grow(cx, &fx, Dock::Right, 30.);
    assert!((dock_len(cx, &fx, Dock::Right) - 310.).abs() < 1.);
    // The pane's double-click gesture, without moving the held pointer.
    let ws = fx.ws.clone();
    with_window(cx, &fx, |w, cx| {
        let p = ws.read(cx).preview().clone();
        p.update(cx, |p, cx| p.set_fullscreen(true, w, cx));
    });
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    assert!(
        !shown(cx, &fx, "preview-resize"),
        "no separator in fullscreen"
    );
    pointer_to(cx, &fx, Dock::Right.grow(at, 60.));
    input(cx, &fx, mouse_up(Dock::Right.grow(at, 60.)));
    assert_eq!(stored_sizes(cx, &fx), (310., 0.));
    keys(cx, &fx, "escape");
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()));
    assert!((dock_len(cx, &fx, Dock::Right) - 310.).abs() < 1.);
}

#[gpui_kit::test]
fn hiding_the_preview_keeps_the_published_size_and_ignores_late_input(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    docked(cx, &fx, Dock::Right, 100);
    let at = press_and_grow(cx, &fx, Dock::Right, 30.);
    run(cx, &fx, CommandId::TogglePreviewPane);
    assert!(!shown(cx, &fx, "preview-pane"));
    pointer_to(cx, &fx, Dock::Right.grow(at, 80.));
    input(cx, &fx, mouse_up(Dock::Right.grow(at, 80.)));
    assert_eq!(stored_sizes(cx, &fx), (310., 0.));
    run(cx, &fx, CommandId::TogglePreviewPane);
    assert!(matches!(content(cx, &fx), PreviewContent::Text { .. }));
    assert!((dock_len(cx, &fx, Dock::Right) - 310.).abs() < 1.);
}

/// A vertical dock shrunk by a short window (#699) starts a drag from its
/// size on screen, so the edge follows the pointer at once (#2005).
#[gpui_kit::test]
fn a_shrunk_dock_drag_starts_from_its_size_on_screen(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    docked(cx, &fx, Dock::Bottom, 100);
    update_settings(cx, &fx, |s| s.preview_pane_height = 600.);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(1200.), px(520.)));
    settle(cx, &fx);
    let shrunk = dock_len(cx, &fx, Dock::Bottom);
    assert!(shrunk < 590., "the short window caps the dock: {shrunk}");
    press_and_grow(cx, &fx, Dock::Bottom, -20.);
    let now = dock_len(cx, &fx, Dock::Bottom);
    assert!(
        (shrunk - now - 20.).abs() < 1.,
        "the edge follows the pointer with no dead zone: {shrunk} → {now}"
    );
}

/// `e2e-tauri/specs/preview-resize.spec.ts`: zoomed pointer resizing, a dock
/// switch during a drag, fullscreen and keyboard resizing, with the real
/// Markdown preview readable throughout.
#[gpui_kit::test]
fn zoomed_pointer_dock_fullscreen_and_keyboard_resizing_keep_the_preview_usable(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    docked(cx, &fx, Dock::Right, 150);
    select(cx, &fx, "re");
    let readable = |cx: &mut TestAppContext| {
        assert!(
            matches!(content(cx, &fx), PreviewContent::Markdown { ref source, .. } if source.contains("Body")),
            "the Markdown preview stays readable"
        );
    };
    readable(cx);
    let pane_before = bounds(cx, &fx, "preview-dock");
    let at = handle_centre(cx, &fx);
    input(cx, &fx, mouse_down(at));
    pointer_to(cx, &fx, Dock::Right.grow(at, 30.));
    let first = bounds(cx, &fx, "preview-dock");
    assert!((f32::from(first.size.width - pane_before.size.width) - 30.).abs() < 1.);
    assert_eq!(first.size.height, pane_before.size.height);
    pointer_to(cx, &fx, Dock::Right.grow(at, 60.));
    input(cx, &fx, mouse_up(Dock::Right.grow(at, 60.)));
    assert_eq!(
        stored_sizes(cx, &fx).0,
        320.,
        "60 visual pixels are 40 design pixels"
    );
    assert!((dock_len(cx, &fx, Dock::Right) - 480.).abs() < 1.);
    readable(cx);

    run(cx, &fx, CommandId::PreviewPanePositionBottom);
    assert!(
        (dock_len(cx, &fx, Dock::Bottom) - 360.).abs() < 1.,
        "the zero height is 240 design / 360 visual pixels"
    );
    let bottom_before = bounds(cx, &fx, "preview-dock");
    let at = press_and_grow(cx, &fx, Dock::Bottom, 30.);
    run(cx, &fx, CommandId::PreviewPanePositionRight);
    assert!((dock_len(cx, &fx, Dock::Right) - 480.).abs() < 1.);
    pointer_to(cx, &fx, point(at.x, at.y - px(60.)));
    input(cx, &fx, mouse_up(point(at.x, at.y - px(60.))));
    assert!(
        (dock_len(cx, &fx, Dock::Right) - 480.).abs() < 1.,
        "late bottom-drag input leaves the right width alone"
    );
    run(cx, &fx, CommandId::PreviewPanePositionBottom);
    assert_eq!(
        bounds(cx, &fx, "preview-dock").size,
        bottom_before.size,
        "the interrupted draft did not stick"
    );
    readable(cx);

    with_window(cx, &fx, |w, cx| w.double_click("preview-content", cx));
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    assert!(!shown(cx, &fx, "preview-resize"));
    let full = bounds(cx, &fx, "preview-pane");
    assert_eq!(full.origin, Point::default());
    assert_eq!(
        full.size,
        size(px(1200.), px(800.)),
        "fullscreen covers the window"
    );
    readable(cx);
    keys(cx, &fx, "escape");
    assert_eq!(bounds(cx, &fx, "preview-dock").size, bottom_before.size);

    // The native spec focuses the separator directly (`handle.focus()`).
    focus_separator(cx, &fx);
    let width = bounds(cx, &fx, "preview-dock").size.width;
    keys(cx, &fx, "up");
    assert_eq!(stored_sizes(cx, &fx).1, 250.);
    let after = bounds(cx, &fx, "preview-dock");
    assert!((f32::from(after.size.height - bottom_before.size.height) - 15.).abs() < 1.);
    assert_eq!(after.size.width, width, "only the dock's axis changes");
    keys(cx, &fx, "home");
    assert_eq!(stored_sizes(cx, &fx).1, 120.);
    keys(cx, &fx, "end");
    assert_eq!(stored_sizes(cx, &fx).1, 600.);
    readable(cx);
    run(cx, &fx, CommandId::TogglePreviewPane);
    assert!(!shown(cx, &fx, "preview-pane"));
    run(cx, &fx, CommandId::TogglePreviewPane);
    readable(cx);
}

// ── Available height (`preview-available-height.spec.ts`, #699) ──────────

fn entry_bounds(
    cx: &mut TestAppContext,
    fx: &Fixture,
    path: &Path,
) -> Option<Bounds<gpui_kit::Pixels>> {
    let id = format!("entry-{}", s(path));
    with_window(cx, fx, move |w, _| {
        w.try_find(gpui_kit::SharedString::from(id))
            .map(|e| e.bounds())
    })
}

/// A restored 600px top or bottom dock at 150% zoom in a 1280×900 window
/// leaves every view a file list that is tall enough, scrolls and takes a
/// click; the dock and its separator stay in the window, and a taller
/// window gives back the saved height (which never changed).
#[gpui_kit::test]
fn a_restored_tall_vertical_dock_leaves_a_usable_file_list_at_150_percent(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for i in 0..40 {
        fs::write(fx.root.join(format!("f{i:02}.txt")), "x").unwrap();
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(1280.), px(900.)));
    update_settings(cx, &fx, |s| {
        s.show_preview_pane = true;
        s.zoom_level = 150.0;
        s.preview_pane_height = 600.;
    });
    let last = fx.root.join("readme.md");
    for dock in [Dock::Bottom, Dock::Top] {
        run(cx, &fx, dock.command());
        for view in [
            CommandId::ViewDetails,
            CommandId::ViewList,
            CommandId::ViewTiles,
        ] {
            run(cx, &fx, view);
            let case = format!("{dock:?} dock, {view:?}");
            let list = bounds(cx, &fx, "pane-1");
            assert!(
                list.size.height > px(100.),
                "{case}: the list keeps room: {list:?}"
            );
            let dock_box = bounds(cx, &fx, "preview-dock");
            let handle = bounds(cx, &fx, "preview-resize");
            for b in [dock_box, handle] {
                assert!(
                    b.top() >= px(0.) && b.bottom() <= px(900.),
                    "{case}: in the window: {b:?}"
                );
            }
            let ws = fx.ws.clone();
            let surface = with_window(cx, &fx, move |w, cx| {
                common::layout::pane_surface(w, ws.read(cx).active_pane().read(cx), cx)
            });
            common::layout::assert_clean(&surface, &case);
            // The list scrolls: the last entry comes into view (a tile can
            // be taller than the list, so its centre is what must show).
            let shown_in_list = |cx: &mut TestAppContext, p: &Path| {
                entry_bounds(cx, &fx, p).is_some_and(|b| {
                    let c = b.center();
                    c.y > list.top() && c.y < list.bottom()
                })
            };
            if view == CommandId::ViewList {
                // List's column flow keeps its 4-row floor; a pane this
                // short scrolls down to it (`.list-scroller.short`,
                // DV-PR1-1): End reveals the last entry's slot, and a
                // vertical wheel scrolls the rows, not the columns.
                lapse(cx, &fx);
                keys(cx, &fx, "home");
                assert!(
                    shown_in_list(cx, &fx.root.join("docs")),
                    "{case}: Home shows the first entry"
                );
                keys(cx, &fx, "end");
                assert!(
                    shown_in_list(cx, &last),
                    "{case}: End reveals the last entry inside the pane"
                );
                let shown = with_window(cx, &fx, |w, _| w.find("list-vbar").bounds());
                assert!(shown.size.height > px(0.), "{case}: a vertical scroller");
            } else {
                input(cx, &fx, scroll(list.center(), 4000., Default::default()));
                assert!(
                    !shown_in_list(cx, &last),
                    "{case}: at the top the last entry is out of view"
                );
                input(cx, &fx, scroll(list.center(), -4000., Default::default()));
                assert!(
                    shown_in_list(cx, &last),
                    "{case}: scrolling reaches the last entry"
                );
            }
            // A real click on a file selects it and previews it.
            let at = entry_bounds(cx, &fx, &last)
                .expect("readme.md in view")
                .center();
            input(cx, &fx, mouse_down(at));
            input(cx, &fx, mouse_up(at));
            assert_eq!(selected_name(cx, &fx), ["readme.md"], "{case}");
            assert!(
                matches!(content(cx, &fx), PreviewContent::Markdown { .. }),
                "{case}"
            );
            // Another selection, so the next view's click is a change.
            select(cx, &fx, "no");
        }
    }
    assert_eq!(stored_sizes(cx, &fx).1, 600., "the saved height is kept");
    run(cx, &fx, CommandId::PreviewPanePositionBottom);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(1800.), px(1500.)));
    settle(cx, &fx);
    assert!(
        dock_len(cx, &fx, Dock::Bottom) > 890.,
        "a taller window restores the preferred height"
    );
    assert_eq!(stored_sizes(cx, &fx).1, 600.);
}

// ── Dock position, fullscreen and the panes under it ──────────────────────

/// `preview-pane-position.spec.ts`: Auto follows the window's shape as it
/// is resized: wide docks right, narrow and tall docks below the files.
#[gpui_kit::test]
fn auto_redocks_as_the_window_changes_shape(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "no");
    let resize = |cx: &mut TestAppContext, w: f32, h: f32| {
        gpui_kit::VisualTestContext::from_window(fx.handle, cx).simulate_resize(size(px(w), px(h)));
        settle(cx, &fx);
    };
    resize(cx, 1400., 900.);
    run(cx, &fx, CommandId::PreviewPanePositionAuto);
    let (dock, list) = (bounds(cx, &fx, "preview-dock"), bounds(cx, &fx, "pane-1"));
    assert!(
        dock.left() > list.left() + list.size.width / 2.,
        "wide: right"
    );
    resize(cx, 700., 900.);
    let (dock, list) = (bounds(cx, &fx, "preview-dock"), bounds(cx, &fx, "pane-1"));
    assert!(
        dock.top() > list.top() + list.size.height / 2.,
        "narrow: below the files"
    );
    assert!(matches!(content(cx, &fx), PreviewContent::Text { .. }));
    resize(cx, 500., 900.);
    let (dock, list) = (bounds(cx, &fx, "preview-dock"), bounds(cx, &fx, "pane-1"));
    assert!(
        dock.bottom() < list.top() + list.size.height / 2.,
        "tall: above the files"
    );
    assert_eq!(
        fx.ws.read_with(cx, |_, cx| AppState::get(cx)
            .settings
            .preview_pane_position
            .clone()),
        "auto",
        "the mode stays Auto"
    );
}

/// `preview-fullscreen-docks.spec.ts`: a window resized while the preview
/// is fullscreen lays the panes out as if docked, so leaving fullscreen
/// changes nothing under it; fullscreen covers the resized window.
#[gpui_kit::test]
fn a_window_resize_during_fullscreen_lays_the_panes_out_as_if_docked(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    for (i, dock) in [Dock::Right, Dock::Bottom, Dock::Top]
        .into_iter()
        .enumerate()
    {
        let window = size(px(1200. - 100. * i as f32), px(800.));
        gpui_kit::VisualTestContext::from_window(fx.handle, cx).simulate_resize(window);
        settle(cx, &fx);
        run(cx, &fx, dock.command());
        select(cx, &fx, "pic1");
        let docked = bounds(cx, &fx, "pane-column");
        with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
        settle(cx, &fx);
        assert!(preview(cx, &fx, |p| p.is_fullscreen()), "{dock:?}");
        assert_eq!(
            bounds(cx, &fx, "pane-column"),
            docked,
            "{dock:?}: panes kept"
        );
        let smaller = size(window.width - px(200.), window.height - px(120.));
        gpui_kit::VisualTestContext::from_window(fx.handle, cx).simulate_resize(smaller);
        settle(cx, &fx);
        let full = bounds(cx, &fx, "preview-pane");
        assert_eq!(
            (full.origin, full.size),
            (Point::default(), smaller),
            "{dock:?}: covers"
        );
        let resized = bounds(cx, &fx, "pane-column");
        assert_ne!(resized, docked, "{dock:?}: the panes follow the window");
        with_window(cx, &fx, |w, cx| w.click("preview-fullscreen-exit", cx));
        settle(cx, &fx);
        assert!(!preview(cx, &fx, |p| p.is_fullscreen()), "{dock:?}");
        assert_eq!(
            bounds(cx, &fx, "pane-column"),
            resized,
            "{dock:?}: leaving fullscreen moves no pane"
        );
    }
}

/// `tiles-preview-layout.spec.ts`: fullscreen leaves the Tiles surface at
/// its docked size (no tile moves on entering or leaving), and the tile
/// tracks fill the surface after a window resize and after the preview is
/// hidden or shown.
#[gpui_kit::test]
fn tiles_keep_their_tracks_through_fullscreen_resize_and_preview_toggles(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    run(cx, &fx, CommandId::ViewTiles);
    select(cx, &fx, "pic1");
    let names = [
        "data.csv",
        "long.rs",
        "notes.txt",
        "pic1.png",
        "pic2.png",
        "readme.md",
    ];
    let tiles = |cx: &mut TestAppContext| -> Vec<Option<Bounds<gpui_kit::Pixels>>> {
        names
            .iter()
            .map(|n| entry_bounds(cx, &fx, &fx.root.join(n)))
            .collect()
    };
    let clean = |cx: &mut TestAppContext, case: &str| {
        let ws = fx.ws.clone();
        let surface = with_window(cx, &fx, move |w, cx| {
            common::layout::pane_surface(w, ws.read(cx).active_pane().read(cx), cx)
        });
        common::layout::assert_clean(&surface, case);
    };
    clean(cx, "docked tiles");
    for exit in ["escape", "click"] {
        let before = tiles(cx);
        with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
        settle(cx, &fx);
        assert!(preview(cx, &fx, |p| p.is_fullscreen()));
        assert_eq!(tiles(cx), before, "entering fullscreen moves no tile");
        if exit == "escape" {
            keys(cx, &fx, "escape");
        } else {
            with_window(cx, &fx, |w, cx| w.click("preview-fullscreen-exit", cx));
            settle(cx, &fx);
        }
        assert!(!preview(cx, &fx, |p| p.is_fullscreen()));
        assert_eq!(tiles(cx), before, "leaving by {exit} moves no tile");
        assert_eq!(selected_name(cx, &fx), ["pic1.png"]);
    }
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(900.), px(720.)));
    settle(cx, &fx);
    clean(cx, "tiles after a window resize");
    let docked = tiles(cx);
    lapse(cx, &fx);
    keys(cx, &fx, "space");
    assert!(!shown(cx, &fx, "preview-pane"));
    clean(cx, "tiles with the preview hidden");
    assert_ne!(tiles(cx), docked, "the tracks reflow into the freed width");
    keys(cx, &fx, "space");
    assert!(shown(cx, &fx, "preview-pane"));
    clean(cx, "tiles with the preview shown again");
    assert_eq!(tiles(cx), docked);
}

// ── Plugin Preview-info sections (ADR 0033: contributions as data;
// `preview-selection-stability.spec.ts`, `preview-image-stable-info.spec.ts`,
// `preview-info-vertical-dock.spec.ts`) ──────────────────────────────────

/// The demo plugin's section paragraph that names the subject.
const DEMO_TEXT: &str = "preview-section-demo.info-text-0";

fn demo_plugin(cx: &mut TestAppContext, fx: &Fixture, on: bool) {
    use explorer_gpui::domain::contributions::{InfoSection, Owner, PreviewFor};
    cx.update(|cx| {
        let registry = &mut cx.global_mut::<AppState>().plugins.registry;
        if on {
            registry.add_owner(Owner {
                id: "demo".into(),
                name: "Demo".into(),
                position: 98,
            });
            let _ = registry.register(ui::plugins::preview_info(
                "demo",
                "demo.info",
                PreviewFor::Files,
                InfoSection {
                    heading: "Demo".into(),
                    paragraphs: vec![
                        "Demo info: {name}".into(),
                        "Replace the settings and the people with a calm lakeside scene at dusk, keeping the original framing.".into(),
                    ],
                    rows: [
                        ("Operation", "Demo render"),
                        ("Resolution", "2K"),
                        ("Aspect ratio", "Keep the same"),
                    ]
                    .map(|(label, value)| (label.into(), value.into()))
                    .into(),
                },
            ));
        } else {
            registry.dispose("demo");
        }
        cx.refresh_windows();
    });
    settle(cx, fx);
}

/// Registers a section of 60 rows from a plugin of its own, as a long
/// provenance section would be.
fn tall_section(cx: &mut TestAppContext, fx: &Fixture) {
    use explorer_gpui::domain::contributions::{InfoSection, Owner, PreviewFor};
    cx.update(|cx| {
        let registry = &mut cx.global_mut::<AppState>().plugins.registry;
        registry.add_owner(Owner {
            id: "tall".into(),
            name: "Tall".into(),
            position: 99,
        });
        registry
            .register(ui::plugins::preview_info(
                "tall",
                "tall.info",
                PreviewFor::Files,
                InfoSection {
                    heading: "Tall".into(),
                    paragraphs: Vec::new(),
                    rows: (0..60)
                        .map(|i| (format!("Row {i}"), "{name}".into()))
                        .collect(),
                },
            ))
            .unwrap();
        cx.refresh_windows();
    });
    settle(cx, fx);
}

/// Two rows of one section may share a label (two "Size" rows from a plugin):
/// each keeps its own element, in order, rather than colliding on one id.
#[gpui_kit::test]
fn info_rows_sharing_a_label_are_each_drawn_in_order(cx: &mut TestAppContext) {
    use explorer_gpui::domain::contributions::{InfoSection, Owner, PreviewFor};
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "pic1");
    cx.update(|cx| {
        let registry = &mut cx.global_mut::<AppState>().plugins.registry;
        registry.add_owner(Owner {
            id: "twin".into(),
            name: "Twin".into(),
            position: 99,
        });
        registry
            .register(ui::plugins::preview_info(
                "twin",
                "twin.info",
                PreviewFor::Files,
                InfoSection {
                    heading: "Twin".into(),
                    paragraphs: Vec::new(),
                    rows: vec![
                        ("Size".into(), "first".into()),
                        ("Size".into(), "second".into()),
                    ],
                },
            ))
            .unwrap();
        cx.refresh_windows();
    });
    settle(cx, &fx);
    assert!(labelled(cx, &fx, "Size: first"));
    assert!(labelled(cx, &fx, "Size: second"));
    let first = bounds(cx, &fx, "preview-section-twin.info-row-0");
    let second = bounds(cx, &fx, "preview-section-twin.info-row-1");
    assert!(second.top() >= first.bottom(), "{first:?} then {second:?}");
}

/// How far the sections' content runs past their region (`scrollHeight -
/// clientHeight`).
fn sections_overflow(cx: &mut TestAppContext, fx: &Fixture) -> f32 {
    let region = bounds(cx, fx, "preview-sections");
    let content = bounds(cx, fx, "preview-sections-content");
    // The region's top border sits above its content.
    f32::from(content.size.height + px(1.) - region.size.height)
}

/// A section draws below the host's info for a file, names it, and lines
/// up with the host's name (docked right, with its labels too) in every
/// dock across the pane's full width. It describes files only, and leaves
/// with its plugin.
#[gpui_kit::test]
fn plugin_preview_info_sections_share_the_host_inset_in_every_dock(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    demo_plugin(cx, &fx, true);
    select(cx, &fx, "pic1");
    assert!(labelled(cx, &fx, "Demo info: pic1.png"));
    for dock in [Dock::Right, Dock::Bottom, Dock::Top] {
        run(cx, &fx, dock.command());
        select(cx, &fx, "pic1");
        let name = bounds(cx, &fx, "preview-filename").left();
        let text = bounds(cx, &fx, DEMO_TEXT).left();
        assert!(
            (text - name).abs() < px(0.5),
            "{dock:?}: {text:?} vs {name:?}"
        );
        if dock == Dock::Right {
            let label = bounds(cx, &fx, "preview-info-label-Size").left();
            assert!(
                (text - label).abs() < px(0.5),
                "{dock:?}: {text:?} vs {label:?}"
            );
        }
        let pane = bounds(cx, &fx, "preview-pane");
        let region = bounds(cx, &fx, "preview-sections");
        assert!(
            region.left() >= pane.left() && region.left() - pane.left() <= px(1.5),
            "{dock:?}: full width {region:?} in {pane:?}"
        );
        assert!((region.right() - pane.right()).abs() <= px(0.5), "{dock:?}");
    }
    select(cx, &fx, "docs");
    assert!(!shown(cx, &fx, "preview-sections"), "a folder: files only");
    select(cx, &fx, "notes");
    assert!(labelled(cx, &fx, "Demo info: notes.txt"));
    demo_plugin(cx, &fx, false);
    assert!(!shown(cx, &fx, "preview-sections"), "gone with its plugin");
}

/// Docked right, the sections' region is sized by the pane alone
/// (`flex: 0 1 min(40%, 24rem)`): a tall section scrolls inside it, the
/// picture keeps its rect, and nothing else overflows the pane.
#[gpui_kit::test]
fn tall_plugin_info_scrolls_in_its_own_region_and_never_moves_the_picture(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    update_settings(cx, &fx, |s| s.preview_pane_width = 380.);
    show_preview(cx, &fx);
    demo_plugin(cx, &fx, true);
    select(cx, &fx, "pic1");
    let short = bounds(cx, &fx, "preview-image");
    assert!(sections_overflow(cx, &fx) <= 1., "the demo section fits");
    tall_section(cx, &fx);
    assert!(shown(cx, &fx, "preview-section-tall.info"));
    assert_eq!(
        bounds(cx, &fx, "preview-image"),
        short,
        "the picture does not move"
    );
    let pane = bounds(cx, &fx, "preview-pane");
    let region = bounds(cx, &fx, "preview-sections");
    assert!(
        sections_overflow(cx, &fx) > 100.,
        "the tall section overflows its region"
    );
    assert!(
        region.bottom() <= pane.bottom() + px(0.5),
        "{region:?} in {pane:?}"
    );
    assert!(
        region.size.height <= (pane.size.height * 0.4).min(px(384.)) + px(1.),
        "min(40%, 24rem): {region:?} in {pane:?}"
    );
    let last = "preview-section-tall.info-row-59";
    assert!(
        bounds(cx, &fx, last).top() > region.bottom(),
        "below the fold"
    );
    input(cx, &fx, scroll(region.center(), -5000., Default::default()));
    let row = bounds(cx, &fx, last);
    assert!(
        row.bottom() <= region.bottom() + px(0.5) && row.top() >= region.top(),
        "scrolled into view: {row:?} in {region:?}"
    );
    assert_eq!(
        bounds(cx, &fx, "preview-image"),
        short,
        "only the section scrolled"
    );
}

/// PS-23 (`.preview-sections { overflow-y: auto }`): a region whose sections
/// overflow draws the thin bar and lays its content out beside it, in the 8px
/// gutter; one that fits has neither.
#[gpui_kit::test]
fn an_overflowing_sections_region_keeps_its_content_clear_of_the_thin_bar(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    update_settings(cx, &fx, |s| s.preview_pane_width = 380.);
    show_preview(cx, &fx);
    demo_plugin(cx, &fx, true);
    select(cx, &fx, "pic1");
    let strip = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, cx| {
            w.render_frame(cx);
            w.try_find("preview-sections-vbar")
                .and_then(|_| {
                    w.within("preview-sections-vbar")
                        .try_find("scrollbar-strip")
                })
                .map(|e| e.bounds())
        })
    };
    let (region, content) = (
        bounds(cx, &fx, "preview-sections"),
        bounds(cx, &fx, "preview-sections-content"),
    );
    assert_eq!(strip(cx), None, "the demo section fits: no bar");
    assert_eq!(content.size.width, region.size.width, "and no gutter");
    tall_section(cx, &fx);
    let strip = strip(cx).expect("the tall section shows the bar");
    let content = bounds(cx, &fx, "preview-sections-content");
    assert_eq!(strip.size.width, px(8.), "{strip:?}");
    assert_eq!(
        content.right(),
        strip.left(),
        "{content:?} beside {strip:?}"
    );
}

/// `PreviewFolderList.svelte` at 140%: rows 24px (33.6 zoomed), not the
/// 34px a rounded height steps (`short-folder-preview` drifted 3px by row 10).
#[gpui_kit::test]
fn folder_preview_rows_step_the_webviews_fractional_pitch(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let dir = fx.root.join("zz-long");
    fs::create_dir(&dir).unwrap();
    for i in 0..60 {
        fs::write(dir.join(format!("child{i:03}.txt")), "").unwrap();
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    update_settings(cx, &fx, |s| s.zoom_level = 140.);
    show_preview(cx, &fx);
    select(cx, &fx, "zz-l");
    let tops: Vec<f32> = with_window(cx, &fx, |w, cx| {
        w.render_frame(cx);
        (0..60usize)
            .map_while(|i| w.try_find(("preview-folder-row", i)))
            .map(|e| f32::from(e.bounds().top()))
            .collect()
    });
    assert!(tops.len() >= 6, "{} rows in view", tops.len());
    let step = (tops[tops.len() - 1] - tops[0]) / (tops.len() - 1) as f32;
    assert!((step - 33.6).abs() <= 0.1, "row pitch {step} (WebKit 33.6)");
}

/// The chrome above a vertical dock's picture: the name row and the
/// sections.
fn chrome_bottom(cx: &mut TestAppContext, fx: &Fixture) -> gpui_kit::Pixels {
    ["preview-filename", "preview-info", "preview-sections"]
        .into_iter()
        .map(|id| bounds(cx, fx, id).bottom())
        .fold(px(0.), |a, b| a.max(b))
}

/// Top and bottom docks give a section its own full-width row as tall as
/// it needs, with the picture right after it; docked right the picture
/// stays above the info.
#[gpui_kit::test]
fn a_vertical_dock_fits_plugin_info_and_draws_the_picture_right_after_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    demo_plugin(cx, &fx, true);
    for dock in [Dock::Bottom, Dock::Top] {
        update_settings(cx, &fx, |s| s.preview_pane_height = 480.);
        run(cx, &fx, dock.command());
        select(cx, &fx, "pic1");
        let at = format!("{dock:?}");
        assert!(sections_overflow(cx, &fx) <= 1., "{at}: no inner scrollbar");
        let chrome = chrome_bottom(cx, &fx);
        let image = bounds(cx, &fx, "preview-image");
        let pane = bounds(cx, &fx, "preview-pane");
        assert!(image.top() >= chrome, "{at}: {image:?} under {chrome:?}");
        assert!(image.top() - chrome <= px(32.), "{at}: no dead space");
        assert!(image.bottom() <= pane.bottom() + px(0.5), "{at}");
        assert!(image.size.height < px(1000.), "{at}: scaled to fit");
        let header = bounds(cx, &fx, "preview-filename");
        let info = bounds(cx, &fx, "preview-info");
        assert!(
            bounds(cx, &fx, "preview-sections").top()
                >= header.bottom().max(info.bottom()) - px(0.5),
            "{at}: the sections row follows the name row"
        );
    }
    update_settings(cx, &fx, |s| s.preview_pane_width = 420.);
    run(cx, &fx, Dock::Right.command());
    select(cx, &fx, "pic1");
    assert!(sections_overflow(cx, &fx) <= 1.);
    let image = bounds(cx, &fx, "preview-image");
    let pane = bounds(cx, &fx, "preview-pane");
    assert!(image.bottom() <= bounds(cx, &fx, "preview-info").top());
    assert!(image.size.width <= pane.size.width && image.top() >= pane.top());
}

/// The 240px default is too short for the name row, the whole section and
/// the picture: the section scrolls, and the picture keeps a usable height
/// (`minmax(min(96px, 40%), 1fr)`) inside the dock.
#[gpui_kit::test]
fn a_short_vertical_dock_scrolls_only_the_section_and_keeps_a_usable_picture(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    demo_plugin(cx, &fx, true);
    update_settings(cx, &fx, |s| s.preview_pane_height = 240.);
    run(cx, &fx, Dock::Bottom.command());
    select(cx, &fx, "pic1");
    assert!(
        sections_overflow(cx, &fx) > 0.,
        "the section is the scroll container"
    );
    let pane = bounds(cx, &fx, "preview-pane");
    let image = bounds(cx, &fx, "preview-image");
    let content = bounds(cx, &fx, "preview-content");
    assert!(
        content.bottom() <= pane.bottom() + px(0.5),
        "nothing else overflows"
    );
    assert!(image.size.height >= px(48.), "a usable picture: {image:?}");
    assert!(image.top() >= chrome_bottom(cx, &fx));
    assert!(image.bottom() <= pane.bottom() + px(0.5));
}

// ── The SVG worker, HTML pictures and decode failures (#208, A:185) ────────

/// Draws until `done` holds, waiting in real time (up to 10 s): SVGs are
/// rasterised on their own thread.
fn wait_for(
    cx: &mut TestAppContext,
    fx: &Fixture,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    for _ in 0..1000 {
        settle(cx, fx);
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

/// The pane's picture as decoded so far: its first frame's size and frame
/// count, an error, or `None` while it decodes.
/// A decoded picture's first frame size and frame count.
type Decoded = ((i32, i32), usize);

fn decoded_now(cx: &mut TestAppContext, fx: &Fixture) -> Option<Result<Decoded, ()>> {
    use explorer_gpui::ui::preview::picture::PreviewPicture;
    let source = preview(cx, fx, |p| p.image_source().map(str::to_string))?;
    let drawn = cx.update(|cx| cx.fetch_asset::<PreviewPicture>(&source))?;
    Some(
        drawn
            .map(|p| {
                let size = p.size(0);
                ((size.width.0, size.height.0), p.frame_count())
            })
            .map_err(|_| ()),
    )
}

fn gif_bytes(w: u16, h: u16, frames: u32) -> Vec<u8> {
    let mut b = b"GIF89a".to_vec();
    b.extend(w.to_le_bytes());
    b.extend(h.to_le_bytes());
    b.extend([0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
    for _ in 0..frames {
        b.extend([0x21, 0xF9, 4, 0, 10, 0, 0, 0]);
        b.extend([0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 1, 0x44, 0]);
    }
    b.push(0x3B);
    b
}

fn refresh(cx: &mut TestAppContext, fx: &Fixture) {
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, fx);
}

/// SVGs draw in a child process, one at a time: a hung one never holds up
/// the pictures after it, its child is killed once the preview moves past
/// it, and coming back to it draws it again rather than serving a failure.
#[gpui_kit::test]
fn a_hung_svg_never_holds_up_the_next_picture(cx: &mut TestAppContext) {
    // The child's faults note in `scratch` when it hangs (FLAKE-8: a child
    // started is not yet hung; one killed before it got there, as a loaded
    // machine's slow start does, never hangs and its return hung for real).
    let scratch = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let helper =
        Helper::at(env!("CARGO_BIN_EXE_explorer-gpui")).with_env(FAULTS_ENV, scratch.path());
    let fx = fixture_with(cx, |s| s.svg = Arc::new(SvgWorker::new(Some(helper))));
    let worker = cx.update(|cx| AppState::get(cx).svg.clone());
    let svg = |fault: &str, w: u32| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="10"><!--te-fault:{fault}--></svg>"#
        )
    };
    // Its child starts slowly, as on a loaded machine, then hangs.
    let slow_then_hung = "slow:400--><!--te-fault:hang-once:sva";
    fs::write(fx.root.join("sva.svg"), svg(slow_then_hung, 10)).unwrap();
    fs::write(fx.root.join("svb.svg"), svg("none", 20)).unwrap();
    refresh(cx, &fx);
    show_preview(cx, &fx);

    select(cx, &fx, "sva");
    wait_for(cx, &fx, "the SVG's child to hang", |_| {
        scratch.path().join("hung-sva").exists()
    });
    let hung = worker.child().unwrap();
    select(cx, &fx, "pic2");
    wait_for(cx, &fx, "the next picture", |cx| {
        decoded_now(cx, &fx) == Some(Ok(((4, 5), 1)))
    });
    wait_for(cx, &fx, "the hung child to be killed", |_| {
        worker.outcomes() == [Outcome::Superseded]
    });
    assert_ne!(worker.child(), Some(hung));
    #[cfg(target_os = "linux")]
    assert!(!Path::new(&format!("/proc/{hung}")).exists(), "reaped");

    select(cx, &fx, "svb");
    wait_for(cx, &fx, "the next SVG", |cx| {
        decoded_now(cx, &fx) == Some(Ok(((40, 20), 1)))
    });
    select(cx, &fx, "sva");
    wait_for(cx, &fx, "the passed-over SVG, drawn on its return", |cx| {
        decoded_now(cx, &fx) == Some(Ok(((20, 20), 1)))
    });
}

/// The header passed but the decode did not (a broken body): the picture
/// gives way to "Cannot preview image".
#[gpui_kit::test]
fn a_picture_whose_decode_fails_says_so(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(
        fx.root.join("broken.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect"#,
    )
    .unwrap();
    refresh(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "bro");
    assert_eq!(pixels_row(cx, &fx).as_deref(), Some("10 \u{d7} 10"));
    wait_for(cx, &fx, "the decode to fail", |cx| {
        decoded_now(cx, &fx) == Some(Err(()))
    });
    assert!(labelled(cx, &fx, "Cannot preview image"));
}

/// An HTML preview draws only `data:` images (the WebView's sandbox:
/// `img-src data:`), each decoded within the budget by the preview's own
/// loader and all of them within one budget for the document; nothing
/// goes to GPUI's loader.
#[gpui_kit::test]
fn html_pictures_are_data_urls_decoded_within_one_document_budget(cx: &mut TestAppContext) {
    use base64::Engine as _;
    use explorer_gpui::ui::preview::picture::DocumentPicture;
    let fx = fixture(cx);
    let url = |bytes: &[u8], mime: &str| {
        format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    };
    // 100 frames of 1024² would keep 400 MiB.
    let bomb = url(&gif_bytes(1024, 1024, 100), "image/gif");
    fs::write(
        fx.root.join("page.html"),
        format!(r#"<p>Pictures</p><img src="{bomb}"><img src="pic1.png"><img src="https://example.com/a.png">{READER}"#),
    )
    .unwrap();
    // Five of 64 MiB each: four fit the document's 256 MiB.
    let quarter = url(&gif_bytes(4096, 4096, 1), "image/gif");
    let quarters: String = (0..5)
        .map(|i| format!(r#"<img alt="{i}" src="{quarter}#{i}">"#))
        .collect();
    fs::write(
        fx.root.join("quarters.html"),
        format!("<p>Q</p>{quarters}{READER}"),
    )
    .unwrap();
    refresh(cx, &fx);
    show_preview(cx, &fx);

    let decoded = |cx: &mut TestAppContext, fx: &Fixture| {
        let keys = preview(cx, fx, |p| p.document_pictures());
        keys.iter()
            .map(|key| {
                cx.update(|cx| cx.fetch_asset::<DocumentPicture>(key))
                    .map(|drawn| {
                        drawn.map(|p| {
                            let size = p.size(0);
                            ((size.width.0, size.height.0), p.frame_count())
                        })
                    })
            })
            .collect::<Vec<_>>()
    };
    select(cx, &fx, "pag");
    wait_for(cx, &fx, "the page's picture", |cx| {
        let d = decoded(cx, &fx);
        !d.is_empty() && d.iter().all(Option::is_some)
    });
    assert_eq!(
        preview(cx, &fx, |p| p.html_page()).engine,
        explorer_gpui::ui::preview::html::HtmlEngine::Reader
    );
    let pictures = decoded(cx, &fx);
    assert_eq!(pictures.len(), 1, "only the data: image is drawn");
    assert_eq!(
        pictures[0].as_ref().unwrap().as_ref().ok(),
        Some(&((1024, 1024), 1)),
        "its first frame, still"
    );
    for unbounded in [
        gpui_kit::Resource::from(fx.root.join("pic1.png")),
        gpui_kit::Resource::Uri("pic1.png".into()),
        gpui_kit::Resource::Uri(bomb.clone().into()),
    ] {
        assert!(!cx.update(|cx| cx.has_asset::<gpui_kit::ImgResourceLoader>(&unbounded)));
    }

    select(cx, &fx, "qua");
    wait_for(cx, &fx, "the document's pictures", |cx| {
        let d = decoded(cx, &fx);
        d.len() == 5 && d.iter().all(Option::is_some)
    });
    let pictures = decoded(cx, &fx);
    let drawn = pictures.iter().filter(|p| matches!(p, Some(Ok(_)))).count();
    assert_eq!(drawn, 4, "the fifth is past the document's budget");
}

/// Fails the helper's page of an HTML document, so the reader shows it as
/// it does whenever Blitz cannot (LB:html-preview-r1): the reader's
/// pictures are what these tests bound.
const READER: &str = "<!--te-fault:panic-->";

/// SVG roots a scan once read small while usvg draws them at their real
/// size (#208): a size inside another attribute's value, a `>` inside a
/// value, a size behind an entity. Each draws 2000² at twice its size.
fn spoofed_svgs() -> [String; 3] {
    let ns = r#"xmlns="http://www.w3.org/2000/svg""#;
    [
        format!(r#"<svg {ns} data-a=' width="1" height="1"' width="2000" height="2000"/>"#),
        format!(r#"<svg {ns} data-a="a>b" width="2000" height="2000"/>"#),
        format!(r#"<!DOCTYPE svg [<!ENTITY w "2000">]><svg {ns} width="&w;" height="&w;"/>"#),
    ]
}

/// The document's budget counts what each picture's decode produced, not
/// what its root claims: six SVGs of 64 MiB each, whose roots read 1×1 or
/// 100×100, fit four to the document's 256 MiB.
#[gpui_kit::test]
fn html_pictures_are_counted_as_drawn_not_as_their_roots_claim(cx: &mut TestAppContext) {
    use base64::Engine as _;
    use explorer_gpui::ui::preview::picture::DocumentPicture;
    let fx = fixture(cx);
    let images: String = spoofed_svgs()
        .iter()
        .flat_map(|svg| [svg.clone(), svg.replace("<svg ", r#"<svg id="twin" "#)])
        .enumerate()
        .map(|(i, svg)| {
            let data = base64::engine::general_purpose::STANDARD.encode(svg);
            format!(r#"<img alt="{i}" src="data:image/svg+xml;base64,{data}">"#)
        })
        .collect();
    fs::write(
        fx.root.join("spoofs.html"),
        format!("<p>S</p>{images}{READER}"),
    )
    .unwrap();
    refresh(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "spo");
    let decoded = |cx: &mut TestAppContext, fx: &Fixture| {
        let keys = preview(cx, fx, |p| p.document_pictures());
        keys.iter()
            .map(|key| {
                cx.update(|cx| cx.fetch_asset::<DocumentPicture>(key))
                    .map(|drawn| drawn.map(|p| p.size(0).width.0))
            })
            .collect::<Vec<_>>()
    };
    wait_for(cx, &fx, "the document's pictures", |cx| {
        let d = decoded(cx, &fx);
        d.len() == 6 && d.iter().all(Option::is_some)
    });
    let pictures = decoded(cx, &fx);
    let drawn: Vec<_> = pictures.iter().filter_map(|p| p.clone()?.ok()).collect();
    assert_eq!(drawn, [4000; 4], "two are past the document's budget");
}

/// The revisit cache counts each picture as what its decode produced:
/// four SVGs of 16M pixels each, whose roots once read 1×1 or 100×100
/// (and still stand in as 2000², until drawn), are more than its 48M, so
/// the oldest is let go once the last is drawn. (A root whose size is
/// behind an entity is unknown and stands in as the whole budget.)
#[gpui_kit::test]
fn the_revisit_cache_counts_pictures_as_drawn_not_as_their_roots_claim(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let [a, b, _] = spoofed_svgs();
    let files = [
        ("wa", a.clone()),
        ("xa", b.clone()),
        ("ya", a.replace("data-a", "data-b")),
        ("za", b.replace("data-a", "data-b")),
    ];
    for (name, svg) in &files {
        fs::write(fx.root.join(format!("{name}.svg")), svg).unwrap();
    }
    refresh(cx, &fx);
    show_preview(cx, &fx);
    // Distinct first letters: typing a name selects no other picture on
    // the way (a revisit would make it recent).
    for (name, _) in &files {
        select(cx, &fx, name);
        wait_for(cx, &fx, name, |cx| {
            decoded_now(cx, &fx) == Some(Ok(((4000, 4000), 1)))
        });
    }
    let path = |name: &str| fx.root.join(format!("{name}.svg"));
    wait_for(cx, &fx, "the oldest to go", |cx| {
        !image_cached(cx, &path("wa"))
    });
    let sizes = cx.update(|cx| AppState::get(cx).decoded.clone());
    let size = |name: &str| sizes.lock().unwrap().pixels(&s(&path(name)));
    assert_eq!(size("wa"), None, "forgotten with its picture");
    assert_eq!(size("za"), Some(16_000_000), "as drawn: 4000²");
    for name in ["xa", "ya", "za"] {
        assert!(
            image_cached(cx, &path(name)),
            "{name} is kept for a revisit"
        );
    }
}

/// A rasteriser that panics fails that picture alone: it says "Cannot
/// preview image", keeps saying so when shown again, and the next SVG
/// still draws.
#[gpui_kit::test]
fn a_panicking_svg_render_fails_only_its_own_picture(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let svg = |fault: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="10"><!--te-fault:{fault}--></svg>"#
        )
    };
    fs::write(fx.root.join("boom.svg"), svg("panic")).unwrap();
    fs::write(fx.root.join("calm.svg"), svg("none")).unwrap();
    refresh(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "boo");
    wait_for(cx, &fx, "the render to fail", |cx| {
        decoded_now(cx, &fx) == Some(Err(()))
    });
    assert!(labelled(cx, &fx, "Cannot preview image"));
    select(cx, &fx, "cal");
    wait_for(cx, &fx, "the next SVG", |cx| {
        decoded_now(cx, &fx) == Some(Ok(((60, 20), 1)))
    });
    select(cx, &fx, "boo");
    wait_for(cx, &fx, "the kept failure", |cx| {
        decoded_now(cx, &fx) == Some(Err(()))
    });
    let worker = cx.update(|cx| AppState::get(cx).svg.clone());
    assert_eq!(
        worker.outcomes(),
        [Outcome::Failed, Outcome::Drawn],
        "not drawn again"
    );
}

/// A child that never answers is killed at its deadline: the picture says
/// "Cannot preview image" while shown, the next picture draws, and coming
/// back to it draws it again (a timeout says nothing about the picture).
#[gpui_kit::test]
fn an_svg_render_past_its_deadline_is_killed_and_retried_on_return(cx: &mut TestAppContext) {
    let worker = Arc::new(SvgWorker::with_deadline(
        Some(svg_helper()),
        // The two that must draw start a process within it, on a busy machine.
        Duration::from_secs(3),
    ));
    let installed = worker.clone();
    let fx = fixture_with(cx, move |s| s.svg = installed);
    let svg = |fault: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="10"><!--te-fault:{fault}--></svg>"#
        )
    };
    fs::write(fx.root.join("stuck.svg"), svg("hang-once:stuck")).unwrap();
    fs::write(fx.root.join("next.svg"), svg("none")).unwrap();
    refresh(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "stu");
    wait_for(cx, &fx, "the deadline", |cx| {
        decoded_now(cx, &fx) == Some(Err(()))
    });
    assert!(labelled(cx, &fx, "Cannot preview image"));
    assert_eq!(worker.outcomes(), [Outcome::TimedOut]);
    select(cx, &fx, "nex");
    wait_for(cx, &fx, "the next SVG", |cx| {
        decoded_now(cx, &fx) == Some(Ok(((60, 20), 1)))
    });
    select(cx, &fx, "stu");
    wait_for(cx, &fx, "the retry", |cx| {
        decoded_now(cx, &fx) == Some(Ok(((60, 20), 1)))
    });
}

/// A PNG, BMP or WebP too large to decode whole here (its RGBA frame past
/// the budget) that the platform can reduce (a non-interlaced PNG of any
/// colour type, or a decode in its own colour type within its limits) draws the
/// platform's display-sized rendition, docked and fullscreen, as the
/// WebView previews it: never "Cannot preview image" (USER-4b).
#[gpui_kit::test]
fn a_picture_too_large_to_decode_whole_draws_its_rendition(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // One RGBA frame of 8192×8200 passes the 256 MiB budget; its RGB (and
    // grey) decode does not.
    let (w, h) = (8192u32, 8200u32);
    {
        let mut rgb = image::RgbImage::from_pixel(w, h, image::Rgb([250, 250, 250]));
        for row in rgb.chunks_mut(w as usize * 3) {
            row[..w as usize / 2 * 3].fill(10);
        }
        rgb.save(fx.root.join("vast.png")).unwrap();
        rgb.save(fx.root.join("wave.webp")).unwrap();
        drop(rgb);
        let mut grey = image::GrayImage::from_pixel(w, h, image::Luma([250]));
        for row in grey.chunks_mut(w as usize) {
            row[..w as usize / 2].fill(10);
        }
        grey.save(fx.root.join("wall.bmp")).unwrap();
        drop(grey);
        // Its RGBA decode passes the budget too: the platform reads its
        // rows one band at a time (#2142).
        let mut rgba = image::RgbaImage::from_pixel(w, h, image::Rgba([250, 250, 250, 255]));
        for row in rgba.chunks_mut(w as usize * 4) {
            row[..w as usize / 2 * 4].fill(10);
        }
        rgba.save(fx.root.join("veil.png")).unwrap();
    }
    refresh(cx, &fx);
    show_preview(cx, &fx);
    for (prefix, name) in [
        ("vas", "vast.png"),
        ("vei", "veil.png"),
        ("wal", "wall.bmp"),
        ("wav", "wave.webp"),
    ] {
        select(cx, &fx, prefix);
        assert!(
            matches!(content(cx, &fx), PreviewContent::Image { .. }),
            "{name}: {:?}",
            content(cx, &fx)
        );
        assert_eq!(
            pixels_row(cx, &fx).as_deref(),
            Some("8192 \u{d7} 8200"),
            "{name}: the source's size"
        );
        wait_for(
            cx,
            &fx,
            name,
            |cx| matches!(decoded_now(cx, &fx), Some(Ok(((pw, ph), 1))) if (pw as u32) < w && (ph as u32) < h),
        );
        assert!(shown(cx, &fx, "preview-image"), "{name} paints");
        assert!(!labelled(cx, &fx, "Cannot preview image"), "{name}");

        with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
        settle(cx, &fx);
        assert!(preview(cx, &fx, |p| p.is_fullscreen()), "{name}");
        wait_for(cx, &fx, "fullscreen", |cx| {
            decoded_now(cx, &fx) == Some(Ok(((4092, 4096), 1)))
        });
        assert!(!labelled(cx, &fx, "Cannot preview image"), "{name}");
        keys(cx, &fx, "escape");
    }
}

/// A GIF its decoder could not hold (it keeps a canvas and a partial frame
/// beside the frame it yields) is refused at its header, and one whose
/// body fails after its header passed gives way to "Cannot preview image":
/// never a broken drawing.
#[gpui_kit::test]
fn a_gif_the_decoder_cannot_draw_says_so(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("huge.gif"), gif_bytes(8000, 8192, 1)).unwrap();
    let mut broken = gif_bytes(40, 30, 1);
    // The frame's LZW data: a code size past the GIF limit.
    let at = broken.len() - 5;
    broken[at] = 0x0F;
    fs::write(fx.root.join("cracked.gif"), broken).unwrap();
    refresh(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "hug");
    wait_for(cx, &fx, "the refusal", |cx| {
        content(cx, &fx) == PreviewContent::Error("Cannot preview image".into())
    });
    assert!(labelled(cx, &fx, "Cannot preview image"));
    select(cx, &fx, "cra");
    assert_eq!(pixels_row(cx, &fx).as_deref(), Some("40 \u{d7} 30"));
    wait_for(cx, &fx, "the decode to fail", |cx| {
        decoded_now(cx, &fx) == Some(Err(()))
    });
    assert!(labelled(cx, &fx, "Cannot preview image"));
}

/// A closed preview shows nothing: the SVG worker forgets what it showed,
/// so its picture is no longer held as wanted.
#[gpui_kit::test]
fn a_closed_preview_is_forgotten_by_the_svg_worker(cx: &mut TestAppContext) {
    use explorer_gpui::ui::preview::picture;
    let _fx = fixture(cx);
    let preview = cx.new(PreviewView::new);
    let owner = preview.entity_id().as_u64();
    cx.update(|cx| picture::shown(owner, Some("/d/icon.svg"), cx));
    let svg = cx.update(|cx| AppState::get(cx).svg.clone());
    let before = svg.remembered().0;
    drop(preview);
    cx.update(|_| {}); // released as the app flushes its effects
    assert_eq!(svg.remembered().0, before - 1, "its entry went with it");
}

/// Evicting a picture GPUI never loaded (or already dropped) starts no
/// load of it: the eviction looks the picture up without fetching it. A
/// fetch would begin a decode (counted as it starts, before GPUI could
/// cancel it) and hand an SVG to the rasteriser.
#[gpui_kit::test]
fn evicting_a_picture_never_loaded_starts_no_load(cx: &mut TestAppContext) {
    use explorer_gpui::ui::preview::picture;
    let fx = fixture(cx);
    let pic = fx.root.join("never.svg");
    fs::write(
        &pic,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>"#,
    )
    .unwrap();
    let (worker, decoded) = cx.update(|cx| {
        let state = AppState::get(cx);
        (state.svg.clone(), state.decoded.clone())
    });
    let started = decoded.lock().unwrap().started();
    with_window(cx, &fx, |w, cx| {
        picture::evict(&s(&pic), w, cx);
        picture::evict(&s(&pic), w, cx);
    });
    assert_eq!(
        decoded.lock().unwrap().started(),
        started,
        "no decode began"
    );
    for _ in 0..50 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!image_cached(cx, &pic), "nothing cached");
    assert_eq!(worker.outcomes(), [], "nothing drawn");
    assert!(worker.is_idle());
}

/// A document retired before a picture's load starts (an element still
/// holding its key) draws nothing and keys nothing more.
#[gpui_kit::test]
fn a_retired_document_starts_no_picture_load(cx: &mut TestAppContext) {
    use base64::Engine as _;
    use explorer_gpui::ui::preview::picture::{self, DocumentPicture};
    let fx = fixture(cx);
    let data = base64::engine::general_purpose::STANDARD.encode(gif_bytes(4, 4, 1));
    let uri: gpui_kit::SharedUri = format!("data:image/gif;base64,{data}").into();
    let doc = picture::Document::new();
    let key = picture::document_image(&doc, &uri).unwrap();
    with_window(cx, &fx, |w, cx| picture::evict_document(&doc, w, cx));
    cx.update(|cx| assert!(cx.fetch_asset::<DocumentPicture>(&key).is_none()));
    cx.run_until_parked();
    let drawn = cx.update(|cx| cx.fetch_asset::<DocumentPicture>(&key));
    assert!(matches!(drawn, Some(Err(_))), "draws none");
    assert!(doc.pictures().is_empty(), "keys none");
}

/// A document's pictures are keyed as their loads start, so a document
/// retired and evicted before any load has run still leaves none behind,
/// and draws none after.
#[gpui_kit::test]
fn a_document_evicted_before_its_pictures_load_leaves_none_behind(cx: &mut TestAppContext) {
    use base64::Engine as _;
    use explorer_gpui::ui::preview::picture::{self, DocumentPicture};
    let fx = fixture(cx);
    let data = base64::engine::general_purpose::STANDARD.encode(gif_bytes(4, 4, 1));
    let uri: gpui_kit::SharedUri = format!("data:image/gif;base64,{data}").into();
    let doc = picture::Document::new();
    let key = picture::document_image(&doc, &uri).unwrap();
    with_window(cx, &fx, |w, cx| {
        assert!(cx.fetch_asset::<DocumentPicture>(&key).is_none(), "loading");
        assert_eq!(doc.pictures().len(), 1, "keyed before its load ran");
        picture::evict_document(&doc, w, cx);
    });
    cx.run_until_parked();
    assert!(!cx.update(|cx| cx.has_asset::<DocumentPicture>(&key)));
    assert!(
        picture::document_image(&doc, &uri).is_none(),
        "draws none after"
    );
}

/// A paragraph with inline code is laid out fragment by fragment
/// (`InlineFlow`); each fragment paints with the body's letter spacing, so
/// it must be measured with it too, or the next fragment starts where the
/// unspaced text would have ended, a gap after every spaced run (batch
/// TEXT). The hovered link's underline is the painted extent of its glyphs.
#[gpui_kit::test]
fn a_paragraph_with_inline_code_places_its_runs_where_they_paint(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(
        fx.root.join("linked.md"),
        "[a link with words](https://example.com)`code` after.\n",
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "li");
    // A link is underlined under the pointer (`a:hover`).
    let at = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.text() == "a link with words")
            .map(|t| t.bounds().center())
            .expect("the link drawn")
    });
    input(
        cx,
        &fx,
        gpui_kit::MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers: Default::default(),
        }
        .to_platform_input(),
    );
    settle(cx, &fx);
    let (link, code, underlines, scale) = with_window(cx, &fx, |w, cx| {
        w.render_frame(cx);
        let texts = gpui_kit::base::test_support::texts(w);
        let bounds = |text: &str| {
            texts
                .iter()
                .find(|t| t.text() == text)
                .map(|t| t.bounds())
                .unwrap_or_else(|| panic!("{text:?} drawn: {texts:?}"))
        };
        (
            bounds("a link with words"),
            bounds("code"),
            w.painted_underlines(),
            w.scale_factor(),
        )
    });
    let underline = underlines
        .iter()
        .map(|u| {
            let b = u.bounds;
            (
                b.origin.x.0 / scale,
                (b.origin.x.0 + b.size.width.0) / scale,
                b.origin.y.0 / scale,
            )
        })
        .find(|&(left, _, y)| {
            (left - f32::from(link.left())).abs() < 1.
                && y > f32::from(link.top())
                && y < f32::from(link.bottom())
        })
        .unwrap_or_else(|| panic!("the link's underline in {underlines:?}"));
    // The code chip's text sits its 4px inset past the link's last glyph.
    let gap = f32::from(code.left()) - underline.1;
    assert!(
        (gap - 4.).abs() < 0.5,
        "the code starts {gap}px past the link's painted end ({underline:?}, {code:?})"
    );
}

/// PS-11 / PIX-1213b: the docked text preview scrolls under the shell's
/// bar, laid out beside it (`.preview-content { overflow: auto }`). Parity
/// `preview-markdown` and `preview-code` (run 2026-12-13-093229, 140%): the
/// WebView's bar sits at the pane's right edge and the content ends 34px
/// (24 design px: 16 padding + the 8px gutter) inside it; GPUI drew no bar
/// and ran the content to 22px (16 padding). A document that fits keeps
/// the 16px and shows no bar.
#[gpui_kit::test]
fn the_docked_text_preview_scrolls_under_a_bar_beside_its_content(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let long: String = (0..80).map(|i| format!("Paragraph {i}.\n\n")).collect();
    fs::write(
        fx.root.join("zz-long.md"),
        format!("---\ntitle: Parity notes\n---\n{long}"),
    )
    .unwrap();
    fs::write(
        fx.root.join("zz-short.md"),
        "---\ntitle: Short\n---\nOne line.\n",
    )
    .unwrap();
    fs::write(fx.root.join("zz-long.txt"), long.clone()).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    for zoom in [100f32, 140.] {
        update_settings(cx, &fx, |s| s.zoom_level = f64::from(zoom));
        let scale = zoom / 100.;
        let context = format!("at {zoom}%");

        select(cx, &fx, "zz-lo");
        assert_eq!(selected_name(cx, &fx), ["zz-long.md"], "{context}");
        settle(cx, &fx);
        let doc = bounds(cx, &fx, "preview-document");
        let panel = bounds(cx, &fx, "preview-properties");
        let inset = f32::from(doc.right() - panel.right()) / scale;
        assert!(
            (inset - 24.).abs() <= 0.6,
            "{context}: long Markdown ends 24px inside: {inset}"
        );
        let thumb = text_thumb(cx, &fx).unwrap_or_else(|| panic!("{context}: a thumb"));
        assert!(
            thumb.left() >= panel.right(),
            "{context}: the bar is beside the content: {thumb:?} {panel:?}"
        );
        let surface = with_window(cx, &fx, |w, _| {
            common::layout::collect(
                w,
                "docked Markdown",
                &["preview-document"],
                common::layout::Rect::of(doc),
                common::layout::Axis::Y,
                |id| {
                    matches!(id, "preview-properties" | "preview-property")
                        .then_some(common::layout::Role::Item)
                },
            )
        });
        common::layout::assert_clean(&surface, &context);

        select(cx, &fx, "zz-s");
        settle(cx, &fx);
        let doc = bounds(cx, &fx, "preview-document");
        let panel = bounds(cx, &fx, "preview-properties");
        let inset = f32::from(doc.right() - panel.right()) / scale;
        assert!(
            (inset - 16.).abs() <= 0.6,
            "{context}: a fitting document keeps 16px: {inset}"
        );
        assert!(
            text_thumb(cx, &fx).is_none(),
            "{context}: no bar when it fits"
        );
    }
    // Plain text scrolls the same way.
    select(cx, &fx, "zz-long.t");
    settle(cx, &fx);
    assert!(text_thumb(cx, &fx).is_some(), "long text: a thumb");
}

/// RN-7 (`keyboard-traversal.spec.ts`): the preview's content is a Tab
/// stop after its separator (`role="region" tabindex="0"`), drawing its
/// ring; Page Down scrolls it from the keyboard and Home brings it back,
/// while the list keeps its selection (the region owns its keys).
#[gpui_kit::test]
fn the_preview_content_is_a_tab_stop_that_scrolls_from_the_keyboard(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let text: String = (0..300).map(|i| format!("line {i}\n")).collect();
    fs::write(fx.root.join("lines.txt"), text).unwrap();
    run(cx, &fx, CommandId::Refresh);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    select(cx, &fx, "li");
    show_preview(cx, &fx);
    assert_eq!(selected_name(cx, &fx), ["lines.txt"]);
    let top = text_box(cx, &fx, "line 0").expect("the first line shows");
    let ringed = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, _| {
            w.within("preview-content")
                .try_find("preview-region-ring")
                .is_some()
        })
    };
    let mut reached = false;
    for _ in 0..40 {
        keys(cx, &fx, "tab");
        if ringed(cx) {
            reached = true;
            break;
        }
    }
    assert!(
        reached,
        "Tab reaches the preview's content, drawing its ring"
    );
    keys(cx, &fx, "pagedown");
    let after = text_box(cx, &fx, "line 0").map(|b| b.origin.y);
    assert!(
        after.is_none_or(|y| y < top.origin.y),
        "Page Down scrolls the text: {top:?} -> {after:?}"
    );
    assert_eq!(
        selected_name(cx, &fx),
        ["lines.txt"],
        "the list keeps its selection"
    );
    keys(cx, &fx, "home");
    assert_eq!(
        text_box(cx, &fx, "line 0").map(|b| b.origin.y),
        Some(top.origin.y),
        "Home scrolls back to the top"
    );
}

/// RN-7 / DV-TAB-1 (`PreviewPane.svelte`): the fullscreen pane's exit
/// button is a `<button>` before its content, so Tab from the keyboard's
/// start of the pane reaches it first, drawing its ring; Enter and Space
/// (on its release) leave fullscreen.
#[gpui_kit::test]
fn the_fullscreen_exit_is_the_first_tab_stop_and_enter_leaves_fullscreen(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    landscape(cx, &fx);
    with_window(cx, &fx, |w, _| w.activate_window());
    let ring = |cx: &mut TestAppContext| {
        use gpui_kit::test::TestQueryExt as _;
        with_window(cx, &fx, |w, _| {
            w.elements()
                .into_iter()
                .filter(|e| format!("{:?}", e.path().last()).contains("control-ring"))
                .map(|e| {
                    let p: Vec<String> = e.path().iter().map(|id| format!("{id:?}")).collect();
                    p[p.len() - 2].clone()
                })
                .collect::<Vec<_>>()
        })
    };
    for key in ["enter", "space"] {
        with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
        assert!(preview(cx, &fx, |p| p.is_fullscreen()), "{key}");
        assert!(ring(cx).is_empty(), "{key}: no ring at rest");
        keys(cx, &fx, "tab");
        assert_eq!(
            ring(cx),
            [r#"Name("preview-fullscreen-exit")"#],
            "{key}: Tab reaches the exit button first"
        );
        if key == "space" {
            // A `<button>` presses on Space's release.
            let ks = gpui_kit::Keystroke::parse("space").unwrap();
            with_window(cx, &fx, |w, cx| {
                w.dispatch_event(
                    gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                        keystroke: ks.clone(),
                        is_held: false,
                        prefer_character_input: false,
                    }),
                    cx,
                )
            });
            assert!(preview(cx, &fx, |p| p.is_fullscreen()), "armed only");
            with_window(cx, &fx, |w, cx| {
                w.dispatch_event(
                    gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke: ks }),
                    cx,
                );
            });
            settle(cx, &fx);
        } else {
            keys(cx, &fx, key);
        }
        assert!(!preview(cx, &fx, |p| p.is_fullscreen()), "{key}: leaves");
    }
}

/// The fullscreen pane cancels the app zoom (`zoom: calc(1 / --app-zoom)`),
/// so its exit button's `:focus-visible` ring is 2 window pixels on the
/// 28px button at every zoom, as the button's own box is.
#[gpui_kit::test]
fn the_fullscreen_exits_ring_ignores_the_app_zoom(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    landscape(cx, &fx);
    with_window(cx, &fx, |w, _| w.activate_window());
    for zoom in [100f32, 150.] {
        update_settings(cx, &fx, |s| s.zoom_level = f64::from(zoom));
        with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
        assert!(preview(cx, &fx, |p| p.is_fullscreen()), "at {zoom}%");
        keys(cx, &fx, "tab");
        let ring = with_window(cx, &fx, |w, _| {
            w.within("preview-fullscreen-exit")
                .find("control-ring")
                .bounds()
        });
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        let drawn = quads
            .iter()
            .rev()
            .find(|q| {
                (q.bounds.origin.x.0 / scale - f32::from(ring.origin.x)).abs() < 0.5
                    && (q.bounds.size.width.0 / scale - f32::from(ring.size.width)).abs() < 0.5
                    && q.border_widths.left.0 > 0.
            })
            .unwrap_or_else(|| panic!("at {zoom}%: the ring is painted"));
        let button = bounds(cx, &fx, "preview-fullscreen-exit");
        assert_eq!(f32::from(button.size.width), 28., "at {zoom}%: unzoomed");
        assert_eq!(ring.size.width, button.size.width - px(2.), "at {zoom}%");
        assert_eq!(
            drawn.border_widths.left.0 / scale,
            2.,
            "at {zoom}%: the ring's width"
        );
        keys(cx, &fx, "escape");
        assert!(!preview(cx, &fx, |p| p.is_fullscreen()), "at {zoom}%: left");
    }
}

/// PIX-3(f) (`preview-markdown`, run 2026-12-14-041742): `.preview-markdown
/// a { color: var(--accent-text, var(--accent)); text-decoration: none }`,
/// underlined only under the pointer. GPUI drew the kit's link: the text
/// colour with a hairline underline.
#[gpui_kit::test]
fn markdown_links_take_the_accent_text_and_underline_only_on_hover(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // Inline code splits the paragraph into runs, so the link is its own.
    fs::write(
        fx.root.join("linked.md"),
        "[example](https://example.com)`code` after.\n",
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "li");
    let link = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.text() == "example")
            .map(|t| t.bounds())
            .expect("the link's own run")
    });
    let accent = cx.read(|cx| ui::theme::hsla(ui::theme::Tokens::get(cx).t.status_text.accent));
    // The underline takes the run's colour, so it shows the link's.
    let underline = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, cx| {
            w.render_frame(cx);
            let scale = w.scale_factor();
            w.painted_underlines()
                .iter()
                .find(|u| {
                    let y = u.bounds.origin.y.0 / scale;
                    y > f32::from(link.top()) && y < f32::from(link.bottom()) + 2.
                })
                .map(|u| u.color)
        })
    };
    assert_eq!(underline(cx), None, "no underline at rest");
    input(
        cx,
        &fx,
        gpui_kit::MouseMoveEvent {
            position: link.center(),
            pressed_button: None,
            modifiers: Default::default(),
        }
        .to_platform_input(),
    );
    settle(cx, &fx);
    let color = underline(cx).expect("underlined under the pointer");
    assert!(
        common::paint::same(color, accent),
        "{color:?} vs {accent:?}"
    );
}

/// PIX-3(f) (`preview-markdown`, run 2026-12-14-041742, aurora): a dark
/// scheme draws WebKitGTK's dark native checkbox, disabled at half
/// opacity: a ticked box (22,84,157) with no lighter edge, an open one
/// (46,46,45) in a (62,66,71) edge (the capture's (19,52,92), (31,33,36)
/// and (39,43,49) over the page's (16,20,27)). GPUI drew the accent with
/// an accent edge, and an open box nearly the page's colour.
#[gpui_kit::test]
fn dark_task_boxes_are_webkits_dark_native_controls(cx: &mut TestAppContext) {
    use common::paint::{paint_at, painted_quads, Paint};
    let fx = fixture(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.theme = "aurora".into()));
    fs::write(fx.root.join("tasks.md"), "- [x] done\n- [ ] open\n").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "ta");
    let (quads, scale) = painted_quads(cx, fx.handle);
    let rgb = |c: gpui_kit::Hsla| {
        let c = gpui_kit::Rgba::from(c);
        ([c.r, c.g, c.b].map(|v| (v * 255.0).round() as i32), c.a)
    };
    for (i, fill, edge) in [
        (0usize, [22, 84, 157], [22, 84, 157]),
        (1, [46, 46, 45], [62, 66, 71]),
    ] {
        let b = with_window(cx, &fx, |w, _| w.find(("md-task-box", i)).bounds());
        let probe = |x: f32| gpui_kit::point(f32::from(b.left()) + x, f32::from(b.center().y));
        let at = |p| match quads.iter().rev().find_map(|q| paint_at(q, scale, p)) {
            Some(Paint::Solid(c)) => rgb(c),
            other => panic!("task box {i}: {other:?}"),
        };
        let near = |(got, a): ([i32; 3], f32), want: [i32; 3], what: &str| {
            assert!(
                got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 2) && (a - 0.5).abs() < 0.01,
                "box {i} {what}: {got:?} at {a} vs {want:?} at half"
            );
        };
        near(at(probe(3.5)), fill, "fill");
        near(at(probe(0.5)), edge, "edge");
    }
}

/// `LB:preview-content-regressions`: the preview font size setting is the
/// one base size of plain text, code and Markdown alike. Doubling it
/// doubles each kind's drawn line (a kind that read its own constant would
/// stay at 12px).
#[gpui_kit::test]
fn the_preview_font_size_scales_text_code_and_markdown_together(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    let measure = |cx: &mut TestAppContext, name: &str, needle: &str| -> Bounds<gpui_kit::Pixels> {
        select(cx, &fx, name);
        let doc = bounds(cx, &fx, "preview-pane");
        with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.visible() && doc.intersects(&t.bounds()))
                .find(|t| t.text().contains(needle))
                .map(|t| t.bounds())
        })
        .unwrap_or_else(|| panic!("{needle:?} drawn for {name}"))
    };
    let kinds = [("notes", "hello"), ("long", "fn x()"), ("readme", "Body")];
    let at = |cx: &mut TestAppContext, size: f32| {
        update_settings(cx, &fx, |s| s.preview_font_size = size);
        kinds.map(|(name, needle)| measure(cx, name, needle))
    };
    let small = at(cx, 12.);
    let large = at(cx, 24.);
    for ((name, _), (a, b)) in kinds.iter().zip(small.iter().zip(large.iter())) {
        let ratio = f32::from(b.size.height) / f32::from(a.size.height);
        assert!(
            (ratio - 2.).abs() < 0.1,
            "{name}: 24px text is twice as tall as 12px: {a:?} -> {b:?}"
        );
    }
}

/// #2572: a long code line runs on in one row, and the preview scrolls
/// sideways to its end, docked and in the large card. Plain text wraps.
#[gpui_kit::test]
fn code_is_not_wrapped_and_scrolls_sideways(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let long = format!("let x = \"{}\";", "word ".repeat(200));
    fs::write(
        fx.root.join("zz-wide.rs"),
        format!("fn f() {{\n{long}\n}}\n"),
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "zz-w");
    for card in [false, true] {
        if card {
            keys(cx, &fx, "ctrl-enter");
        }
        let line = |cx: &mut TestAppContext, i: usize| {
            with_window(cx, &fx, |w, _| w.find(("preview-line", i)).bounds())
        };
        let (doc, short, wide) = (bounds(cx, &fx, "preview-code"), line(cx, 0), line(cx, 1));
        assert_eq!(wide.size.height, short.size.height, "card {card}: one row");
        assert!(
            wide.right() > doc.right(),
            "card {card}: {wide:?} in {doc:?}"
        );
        let sideways = gpui_kit::ScrollEvent {
            position: doc.center(),
            delta: gpui_kit::ScrollDelta::Pixels(point(px(-100_000.), px(0.))),
            modifiers: Default::default(),
            touch_phase: gpui_kit::TouchPhase::Moved,
            source: Default::default(),
        };
        with_window(cx, &fx, |w, cx| {
            w.dispatch_event(sideways.clone().to_platform_input(), cx);
        });
        settle(cx, &fx);
        let end = line(cx, 1).right();
        assert!(
            end <= doc.right() && end > doc.right() - px(60.),
            "card {card}: its end is reached: {end:?} in {doc:?}"
        );
        with_window(cx, &fx, |w, cx| {
            let back = gpui_kit::ScrollEvent {
                delta: gpui_kit::ScrollDelta::Pixels(point(px(100_000.), px(0.))),
                ..sideways
            };
            w.dispatch_event(back.to_platform_input(), cx);
        });
        settle(cx, &fx);
    }
}

/// #2573: Enter in the large card closes it and opens the file; the repeats
/// of a held Ctrl+Enter do not, and a folder is gone into.
#[gpui_kit::test]
fn enter_in_the_large_preview_opens_what_it_shows(cx: &mut TestAppContext) {
    let opened = Arc::new(std::sync::Mutex::new(Vec::<PathBuf>::new()));
    let log = opened.clone();
    let fx = fixture_with(cx, move |state| {
        state.launcher = Arc::new(move |path: &Path, _: Option<u32>| {
            log.lock().unwrap().push(path.to_path_buf());
            Ok(())
        });
    });
    select(cx, &fx, "notes");
    keys(cx, &fx, "ctrl-enter");
    let held = gpui_kit::KeyDownEvent {
        keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
        is_held: true,
        prefer_character_input: false,
    };
    with_window(cx, &fx, |w, cx| {
        w.dispatch_event(held.to_platform_input(), cx);
    });
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_modal()), "a repeat");
    assert!(opened.lock().unwrap().is_empty());
    keys(cx, &fx, "enter");
    assert!(!preview(cx, &fx, |p| p.is_modal()), "it closes");
    let names: Vec<_> = (opened.lock().unwrap().iter())
        .map(|p| p.file_name().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["notes.txt"]);
}

/// #2644: going into full screen from the large card and stepping back to it
/// both keep the preview focused, so Escape and the card's shortcut still close
/// it even when a child control (whose ElementState focus handle is dropped as
/// the card wrapper mounts/unmounts) held focus.
#[gpui_kit::test]
fn fullscreen_transitions_from_the_large_card_keep_escape_and_toggle_working(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    landscape(cx, &fx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_preview_pane = false));
    settle(cx, &fx);
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            s.keybindings
                .insert("view.openLargePreview".into(), Some("Space".into()));
            s.keybindings.insert("view.togglePreviewPane".into(), None);
        });
        explorer_gpui::ui::actions::rebind(cx);
    });

    for key in ["escape", "space"] {
        keys(cx, &fx, "space");
        settle(cx, &fx);
        assert!(shown(cx, &fx, "preview-card"), "{key}: opens as card");
        let small = bounds(cx, &fx, "preview-image");
        press_at(cx, &fx, small.center());
        settle(cx, &fx);
        assert!(!shown(cx, &fx, "preview-card"), "{key}: enters fullscreen");
        // Focus the exit button (ElementState focus handle), then activate it
        // to step back to the card: the card wrapper remounts and drops the
        // old button handle, so PreviewView must reclaim focus.
        keys(cx, &fx, "tab");
        settle(cx, &fx);
        keys(cx, &fx, "enter");
        settle(cx, &fx);
        assert!(
            shown(cx, &fx, "preview-card"),
            "{key}: stepped back to card"
        );
        keys(cx, &fx, key);
        settle(cx, &fx);
        assert!(
            !preview(cx, &fx, |p| p.is_fullscreen()),
            "{key}: closes card after returning from fullscreen"
        );
    }

    // Same on the way into fullscreen: a focused child control in the card
    // must not leave Escape or Space dead once fullscreen drops its handle.
    for key in ["escape", "space"] {
        keys(cx, &fx, "space");
        settle(cx, &fx);
        assert!(shown(cx, &fx, "preview-card"), "{key} in: opens as card");
        keys(cx, &fx, "tab");
        settle(cx, &fx);
        let small = bounds(cx, &fx, "preview-image");
        press_at(cx, &fx, small.center());
        settle(cx, &fx);
        assert!(
            !shown(cx, &fx, "preview-card"),
            "{key} in: enters fullscreen"
        );
        keys(cx, &fx, key);
        settle(cx, &fx);
        if key == "escape" {
            assert!(shown(cx, &fx, "preview-card"), "escape: returns to card");
            keys(cx, &fx, "escape");
            settle(cx, &fx);
        }
        assert!(
            !preview(cx, &fx, |p| p.is_fullscreen()),
            "{key} in: closes preview"
        );
    }
}

/// #2676: a section of a JSON file closes on its caret, leaving its first
/// line and its bracket, and opens again on the next click. Two quick clicks
/// do not open the large card. Another file starts with every section open.
#[gpui_kit::test]
fn a_json_section_closes_and_opens_on_its_caret(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let json = "{\n  \"a\": {\n    \"b\": 1,\n    \"c\": 2\n  },\n  \"d\": 3\n}";
    fs::write(fx.root.join("zz-one.json"), json).unwrap();
    fs::write(fx.root.join("zz-two.json"), json).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "zz-o");
    let lines = |cx: &mut TestAppContext| -> Vec<usize> {
        with_window(cx, &fx, |w, _| {
            (0..7usize)
                .filter(|i| !w.find_all(("preview-line", *i)).is_empty())
                .collect()
        })
    };
    let click = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, cx| w.click(("preview-section", 1usize), cx));
        settle(cx, &fx);
    };
    assert_eq!(lines(cx), [0, 1, 2, 3, 4, 5, 6]);
    click(cx);
    assert_eq!(lines(cx), [0, 1, 4, 5, 6]);
    let pane = bounds(cx, &fx, "preview-pane");
    click(cx);
    assert_eq!(lines(cx), [0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(bounds(cx, &fx, "preview-pane"), pane);

    click(cx);
    select(cx, &fx, "zz-t");
    assert_eq!(lines(cx), [0, 1, 2, 3, 4, 5, 6]);
}
