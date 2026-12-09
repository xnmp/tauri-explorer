//! Headless tests for the preview pane: real files in a temp dir, the real
//! workspace, simulated input. Each test asserts what the preview shows for
//! a selection (content, header, info rows, layout), not internal state.

mod common;

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::preview::InfoRow;
use explorer_gpui::model::preview::PreviewContent;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::preview::PreviewView;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt};
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, InputEvent as _, Point,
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

/// root/{docs/inner/{a.txt,b.txt}, empty/, bad.csv, blob.bin, bundle.zip,
/// data.csv, long.rs, my file.txt, notes.txt, pic1.png, pic2.png, readme.md}
fn fixture(cx: &mut TestAppContext) -> Fixture {
    private_cache();
    // Image renditions are made on the platform runtime, in real time.
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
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
        // Deterministic: blocking work runs on the test scheduler.
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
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
    cx.dispatch_action(fx.handle, Run(id));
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
    // 2 lines x 19.8 + 20px padding + 2px border: the long line did not wrap.
    assert!(
        (f32::from(code.size.height) - (2. * 12. * 1.65 + 22.)).abs() <= 1.,
        "no wrapping: {code:?}"
    );
    let drawn = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| {
                t.visible() && (code.contains(&t.bounds().center()) || t.text().contains("xxxx"))
            })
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
    // Task items: a 13px box each, after the item's bullet.
    for i in 0..2usize {
        let b = with_window(cx, &fx, |w, _| {
            w.try_find(("md-task-box", i)).map(|e| e.bounds())
        })
        .unwrap_or_else(|| panic!("task box {i} drawn"));
        assert!(
            (b.size.width - px(13.)).abs() < px(0.5) && (b.size.height - px(13.)).abs() < px(0.5),
            "13px box: {b:?}"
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
                if id.starts_with("md-task-item-") || id.starts_with("md-table-col-") {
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

/// `.preview-code` / `.preview-text`: `white-space: pre-wrap` and
/// `word-break: break-all`. The parity report found GPUI's code cut at the
/// pane edge (`-> HashMap`, `the quick b`), unwrapped and unhighlighted,
/// where the WebView wraps and colours it. Every line stays inside the
/// document's 16px padding, and the long one takes several lines.
#[gpui_kit::test]
fn code_and_text_wrap_inside_the_preview_and_code_is_highlighted(cx: &mut TestAppContext) {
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
    for (prefix, id, wrapped) in [
        ("wide", "preview-code", long.clone()),
        ("wider", "preview-text", "x".repeat(600)),
    ] {
        select(cx, &fx, prefix);
        let doc = bounds(cx, &fx, id);
        let texts = with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.visible())
                .map(|t| (t.text().to_string(), t.bounds()))
                .collect::<Vec<_>>()
        });
        let (_, line) = texts
            .iter()
            .find(|(t, _)| *t == wrapped)
            .unwrap_or_else(|| panic!("{prefix}: the long line is drawn"));
        assert!(
            line.left() >= doc.left() + px(15.5) && line.right() <= doc.right() - px(15.5),
            "{prefix}: wrapped inside the 16px padding: {line:?} in {doc:?}"
        );
        assert!(
            line.size.height > px(2. * 12. * 1.6 - 0.5),
            "{prefix}: the long line wraps onto several lines: {line:?}"
        );
    }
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
    );
    assert!(!squares.is_empty());
    let (x, y) = squares
        .iter()
        .copied()
        .find(|(x, y)| *x >= 0. && *y >= 0.)
        .unwrap();
    let (ox, oy) = (f32::from(area.left()), f32::from(area.top()));
    assert!(checker_at(ox + x + 3., oy + y + 3.), "a filled square");
    let neighbour = if x >= 6. { x - 3. } else { x + 9. };
    assert!(
        !checker_at(ox + neighbour, oy + y + 3.),
        "its neighbour is not"
    );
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

    // A second click on the picture reverts, like the WebView.
    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    with_window(cx, &fx, |w, cx| w.click("preview-image", cx));
    settle(cx, &fx);
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()));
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

#[gpui_kit::test]
fn a_fullscreen_file_deleted_on_disk_returns_the_keyboard_to_the_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    show_preview(cx, &fx);
    select(cx, &fx, "no");
    with_window(cx, &fx, |w, cx| w.double_click("preview-content", cx));
    settle(cx, &fx);
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    fs::remove_file(fx.root.join("notes.txt")).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()));
    assert!(labelled(cx, &fx, "Select a file to preview"));
    keys(cx, &fx, "ctrl-a");
    assert_eq!(
        selected_name(cx, &fx).len(),
        11,
        "the file list has the keys"
    );
}

fn image_cached(cx: &mut TestAppContext, path: &Path) -> bool {
    let source = gpui_kit::ImageSource::from(path.to_path_buf());
    cx.update(|cx| source.is_asset_cached(cx))
}

#[gpui_kit::test]
fn images_leave_the_cache_when_the_preview_moves_on(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let pic = fx.root.join("pic2.png");
    show_preview(cx, &fx);
    select(cx, &fx, "pic2");
    assert!(
        image_cached(cx, &pic),
        "shown images load through the cache"
    );
    select(cx, &fx, "no");
    assert!(
        !image_cached(cx, &pic),
        "a previewed image is not kept decoded"
    );
    // An edit on disk shows the new pixels: the old entry is gone, so the
    // file is read again.
    select(cx, &fx, "pic2");
    image::RgbaImage::new(8, 6).save(&pic).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(labelled(cx, &fx, "Pixels: 8 \u{d7} 6"));
    assert!(image_cached(cx, &pic), "reloaded");
}
