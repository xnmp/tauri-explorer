//! The image editor (`ImageCropEditor.svelte`, #681, #982) against the real
//! platform capture and save: real PNGs in temp dirs, the real workspace,
//! and pixel-exact checks of what lands on disk. Mirrors
//! `e2e/image-crop.spec.ts`, `e2e/image-editor.spec.ts` (core editor),
//! `e2e/thumbnail-crop-refresh.spec.ts` and the native `image-crop` spec.
//! Held captures and saves wrap the real backend (`model::image_crop`).

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::layout::{self, Axis, Role};
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::image_crop::{Edge, Phase};
use explorer_gpui::domain::toast::ToastKind;
use explorer_gpui::model::image_crop::{Capture, ImageCrop, Native, Reply, SaveRequest};
use explorer_gpui::model::mutations::{ClientId, Forward, Mutations};
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::image_editor::{ImageEditorView, Target};
use explorer_gpui::ui::workspace::{Overlay, WorkspaceView};
use explorer_platform::files::mutation::FileMutationReceipt;
use futures::channel::oneshot;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::InputEvent as _;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point,
    SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

const W: u32 = 512;
const H: u32 = 384;

/// The thumbnail service caches under `XDG_CACHE_HOME`: a private one
/// under the target dir, set before any test reaches it.
fn private_cache() {
    static HOME: std::sync::Once = std::sync::Once::new();
    HOME.call_once(|| {
        std::env::set_var(
            "XDG_CACHE_HOME",
            Path::new(env!("CARGO_TARGET_TMPDIR")).join("xdg-cache-crop"),
        );
    });
}

/// A 512 × 384 RGBA image whose every pixel differs from its neighbours
/// (so an off-by-one crop shows), red left of x = 300 and blue right of it
/// (so a thumbnail's centre tells a crop from the original), with partial
/// alpha in a band.
fn picture() -> image::RgbaImage {
    image::RgbaImage::from_fn(W, H, |x, y| {
        let (r, b) = if x < 300 { (220, 20) } else { (20, 220) };
        let g = ((x + 3 * y) % 16) as u8;
        let a = if (100..110).contains(&y) { 128 } else { 255 };
        image::Rgba([r + (x % 7) as u8, g, b + (y % 5) as u8, a])
    })
}

/// A wrapper over the real backend that can hold a capture or a save until
/// the test releases it, refuse a save, and count saves.
#[derive(Default)]
struct Held {
    capture: Mutex<Option<oneshot::Receiver<Result<(), String>>>>,
    save: Mutex<Option<oneshot::Receiver<Result<(), String>>>>,
    saves: Mutex<usize>,
}

impl Held {
    fn hold_capture(&self) -> oneshot::Sender<Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        *self.capture.lock().unwrap() = Some(rx);
        tx
    }

    fn hold_save(&self) -> oneshot::Sender<Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        *self.save.lock().unwrap() = Some(rx);
        tx
    }

    fn saves(&self) -> usize {
        *self.saves.lock().unwrap()
    }
}

impl ImageCrop for Held {
    fn capture(&self, path: String) -> Reply<Capture> {
        let gate = self.capture.lock().unwrap().take();
        let real = Native.capture(path);
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.await.unwrap_or(Ok(()))?;
            }
            real.await
        })
    }

    fn save(
        &self,
        mutations: &Arc<Mutations>,
        client: ClientId,
        request: SaveRequest,
    ) -> Pin<Box<dyn std::future::Future<Output = Forward<FileMutationReceipt>> + Send>> {
        *self.saves.lock().unwrap() += 1;
        let gate = self.save.lock().unwrap().take();
        let real = Native.save(mutations, client, request);
        Box::pin(async move {
            if let Some(gate) = gate {
                if let Err(error) = gate.await.unwrap_or(Ok(())) {
                    return Forward {
                        result: Err(error),
                        cancelled: false,
                        warning: None,
                        affected: Vec::new(),
                    };
                }
            }
            real.await
        })
    }
}

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    crop: Arc<Held>,
}

/// root/{notes.txt, screenshot.png, sub/}, at `width` × `height`.
fn fixture_sized(cx: &mut TestAppContext, width: f32, height: f32) -> Fixture {
    private_cache();
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    picture().save(root.join("screenshot.png")).unwrap();
    let start = explorer_gpui::domain::wire::to_wire(&root);
    // No real watcher: what refreshes must come from the app itself.
    let watcher = ManualWatcher::default();
    let crop = Arc::new(Held::default());
    let backend = crop.clone();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher);
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.image_crop = backend;
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(width), px(height)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    // Focus and blur reach their listeners only in an active window.
    cx.update_window(handle, |_, w, _| w.activate_window())
        .unwrap();
    let fx = Fixture {
        _dir: dir,
        root,
        handle,
        ws,
        crop,
    };
    settle(cx, &fx);
    fx
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_sized(cx, 1200., 800.)
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

/// Runs the scheduler and draws without waiting for tracked platform work
/// (a held capture or save never settles until released).
fn pump(cx: &mut TestAppContext, fx: &Fixture) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
    }
}

/// One raw key press (`down`, `held` for an auto-repeat) or release, as
/// the platform sends them; `keys` only presses.
fn key_event(cx: &mut TestAppContext, fx: &Fixture, down: bool, key: &'static str, held: bool) {
    let keystroke = gpui_kit::Keystroke::parse(key).unwrap();
    cx.update_window(fx.handle, move |_, w, cx| {
        let event = if down {
            gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                keystroke,
                is_held: held,
                prefer_character_input: false,
            })
        } else {
            gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke })
        };
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn keys_held(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    pump(cx, fx);
}

fn select(cx: &mut TestAppContext, fx: &Fixture, prefix: &str) {
    cx.executor().advance_clock(Duration::from_secs(1));
    let strokes: Vec<String> = prefix.chars().map(String::from).collect();
    keys(cx, fx, &strokes.join(" "));
}

fn path(fx: &Fixture, name: &str) -> String {
    explorer_gpui::domain::wire::to_wire(&fx.root.join(name))
}

fn editor(cx: &mut TestAppContext, fx: &Fixture) -> Option<Entity<ImageEditorView>> {
    fx.ws.read_with(cx, |ws, _| match ws.overlay() {
        Some(Overlay::ImageEditor(v)) => Some(v.clone()),
        _ => None,
    })
}

fn read<R>(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&ImageEditorView) -> R) -> R {
    let view = editor(cx, fx).expect("the editor is open");
    view.read_with(cx, |v, _| f(v))
}

fn edges(cx: &mut TestAppContext, fx: &Fixture) -> [u32; 4] {
    let r = read(cx, fx, |v| v.rect()).expect("a selection");
    [r.left, r.top, r.right, r.bottom]
}

/// Selects screenshot.png and runs Crop Image….
fn open(cx: &mut TestAppContext, fx: &Fixture) {
    select(cx, fx, "sc");
    cx.dispatch_action(fx.handle, Run::keys(CommandId::CropImage));
    settle(cx, fx);
}

fn bounds(
    cx: &mut TestAppContext,
    fx: &Fixture,
    id: impl Into<ElementId>,
) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, move |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn name(id: &str) -> ElementId {
    ElementId::from(SharedString::from(id.to_string()))
}

fn texts_in(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<String> {
    let want = name(id);
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = name(id);
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
}

fn drag(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    cx.update_window(fx.handle, |_, w, cx| w.drag(from, to, cx))
        .unwrap();
    settle(cx, fx);
}

fn centre(b: Bounds<Pixels>) -> Point<Pixels> {
    b.center()
}

/// The window point over image pixel (`x`, `y`), rounded to whole window
/// pixels as a pointer is.
fn at_pixel(image: Bounds<Pixels>, x: f32, y: f32) -> Point<Pixels> {
    point(
        px((f32::from(image.origin.x) + x / W as f32 * f32::from(image.size.width)).round()),
        px((f32::from(image.origin.y) + y / H as f32 * f32::from(image.size.height)).round()),
    )
}

/// The image pixel a window point lands on (`Math.round`, as the spec).
fn pixel_at(image: Bounds<Pixels>, p: Point<Pixels>) -> (u32, u32) {
    let x = (f32::from(p.x) - f32::from(image.origin.x)) / f32::from(image.size.width) * W as f32;
    let y = (f32::from(p.y) - f32::from(image.origin.y)) / f32::from(image.size.height) * H as f32;
    (x.round() as u32, y.round() as u32)
}

/// Types `text` into the pixel field for `edge` and presses `commit`.
fn type_field(cx: &mut TestAppContext, fx: &Fixture, edge: Edge, text: &str, commit: &str) {
    click(cx, fx, &format!("crop-field-{}", edge.name()));
    keys(
        cx,
        fx,
        &format!("{} backspace", common::field_chord("ctrl-a")),
    );
    if !text.is_empty() {
        cx.simulate_input(fx.handle, text);
    }
    keys(cx, fx, commit);
}

fn focused(cx: &mut TestAppContext, fx: &Fixture) -> Option<Target> {
    let view = editor(cx, fx).expect("the editor is open");
    cx.update_window(fx.handle, |_, w, cx| view.read(cx).focused(w, cx))
        .unwrap()
}

/// Tabs to `target`, as `element.focus()` does in the WebView spec (a
/// click on a handle is a zero-length drag that commits its pixel).
fn focus_on(cx: &mut TestAppContext, fx: &Fixture, target: Target) {
    let mut seen = Vec::new();
    for _ in 0..40 {
        let now = focused(cx, fx);
        if now == Some(target) {
            return;
        }
        seen.push(now);
        keys(cx, fx, "tab");
    }
    panic!("{target:?} is not reachable with Tab: {seen:?}");
}

fn field(cx: &mut TestAppContext, fx: &Fixture, edge: Edge) -> String {
    let view = editor(cx, fx).expect("the editor is open");
    cx.read(|cx| view.read(cx).field_text(edge, cx))
}

fn output(cx: &mut TestAppContext, fx: &Fixture) -> String {
    texts_in(cx, fx, "crop-output").join("")
}

fn decode(path: &Path) -> image::RgbaImage {
    image::open(path).unwrap().to_rgba8()
}

/// Whether `saved` holds exactly the source's pixels at (`x`, `y`).
fn exact_crop(saved: &image::RgbaImage, x: u32, y: u32) -> bool {
    let source = picture();
    saved
        .enumerate_pixels()
        .all(|(i, j, p)| source.get_pixel(x + i, y + j) == p)
}

fn listed(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        let st = &ws.active_pane().read(cx).state;
        (0..st.len())
            .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
            .collect()
    })
}

fn toasts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(ToastKind, String)> {
    fx.ws.read_with(cx, |ws, _| ws.toasts())
}

/// The palette's rows after typing `query`; closes it again.
fn palette(cx: &mut TestAppContext, fx: &Fixture, query: &str) -> Vec<String> {
    keys(cx, fx, "ctrl-shift-p");
    cx.simulate_input(fx.handle, query);
    settle(cx, fx);
    let rows = fx.ws.read_with(cx, |ws, cx| {
        ws.picker()
            .map(|p| p.read(cx).item_labels())
            .unwrap_or_default()
    });
    keys(cx, fx, "escape");
    rows
}

// ── Opening ────────────────────────────────────────────────────────────────

/// `file.cropImage` is offered only for exactly one croppable image.
#[gpui_kit::test]
fn crop_image_is_offered_for_one_selected_image(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let crop = "Crop Image\u{2026}".to_string();
    select(cx, &fx, "n");
    assert!(
        !palette(cx, &fx, "crop").contains(&crop),
        "not for a text file"
    );
    select(cx, &fx, "sc");
    assert!(palette(cx, &fx, "crop").contains(&crop));
    keys(cx, &fx, "ctrl-a");
    assert!(
        !palette(cx, &fx, "crop").contains(&crop),
        "not for several items"
    );
}

/// The editor opens over the selection with its title, the file's name and
/// size, the full image selected and every control the WebView shows.
#[gpui_kit::test]
fn the_editor_shows_the_image_with_everything_selected(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx);
    assert_eq!(read(cx, &fx, |v| v.phase()), Phase::Editing);
    assert_eq!(edges(cx, &fx), [0, 0, W, H]);
    let header = texts_in(cx, &fx, "image-editor");
    for want in [
        "Edit image",
        "screenshot.png \u{b7} 512 \u{d7} 384",
        "Drag edges or corners to crop. Drag inside to move.",
        "Fit",
        "Selected: 512 \u{d7} 384 px",
        "Reset",
        "Cancel",
        "Replace original\u{2026}",
        "Save copy",
    ] {
        assert!(header.iter().any(|t| t == want), "{want:?} in {header:?}");
    }
    assert_eq!(field(cx, &fx, Edge::Right), "512");
    // The image is fitted inside the stage's 24px padding, aspect kept.
    let stage = bounds(cx, &fx, name("crop-stage")).unwrap();
    let image = bounds(cx, &fx, name("crop-image")).unwrap();
    assert!(image.origin.x >= stage.origin.x + px(24.) - px(0.5));
    assert!(image.bottom() <= stage.bottom() - px(24.) + px(0.5));
    let ratio = f32::from(image.size.width) / f32::from(image.size.height);
    assert!((ratio - W as f32 / H as f32).abs() < 0.01, "{ratio}");
    // `.editor-image` stacks the controls and the pixel fields with no gap;
    // the 12px card gap comes before the footer (`.crop-editor`).
    let zoom = bounds(cx, &fx, name("crop-zoom")).unwrap();
    let dims = bounds(cx, &fx, name("crop-dimensions")).unwrap();
    assert!(
        (dims.origin.y - zoom.bottom()).abs() < px(0.5),
        "{zoom:?} {dims:?}"
    );
    let footer = bounds(cx, &fx, name("crop-footer")).unwrap();
    assert!(
        (footer.origin.y - dims.bottom() - px(12.)).abs() < px(0.5),
        "{dims:?} {footer:?}"
    );
    // Escape closes it, leaving the image alone.
    keys(cx, &fx, "escape");
    assert!(editor(cx, &fx).is_none());
}

// ── Editing ────────────────────────────────────────────────────────────────

/// `image-crop.spec.ts` "crop edges and saved PNG pixels": each edge
/// dragged to its nearest reachable pixel moves only that edge; arrow keys
/// make it exact; Save copy writes exactly those pixels, alpha included,
/// leaves the original, lists the copy and says where it went.
#[gpui_kit::test]
fn dragged_edges_save_exactly_the_selected_pixels(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let before = fs::read(fx.root.join("screenshot.png")).unwrap();
    open(cx, &fx);
    for (edge, position) in [
        (Edge::Left, 32u32),
        (Edge::Top, 24),
        (Edge::Right, 480),
        (Edge::Bottom, 360),
    ] {
        let image = bounds(cx, &fx, name("crop-image")).unwrap();
        let handle = bounds(cx, &fx, name(&format!("crop-edge-{}", edge.name()))).unwrap();
        let from = centre(handle);
        let target = at_pixel(image, position as f32, position as f32);
        let to = if edge.horizontal() {
            point(target.x, from.y)
        } else {
            point(from.x, target.y)
        };
        let others: Vec<u32> = {
            let e = edges(cx, &fx);
            Edge::ALL
                .iter()
                .zip(e)
                .filter(|(o, _)| **o != edge)
                .map(|(_, v)| v)
                .collect()
        };
        drag(cx, &fx, from, to);
        let (px_x, px_y) = pixel_at(image, to);
        let nearest = if edge.horizontal() { px_x } else { px_y };
        let now = edges(cx, &fx);
        let got = now[Edge::ALL.iter().position(|e| *e == edge).unwrap()];
        assert_eq!(got, nearest, "{edge:?} lands on the pointer's pixel");
        assert!(got.abs_diff(position) <= 1, "{edge:?}: {got} vs {position}");
        let rest: Vec<u32> = Edge::ALL
            .iter()
            .zip(now)
            .filter(|(o, _)| **o != edge)
            .map(|(_, v)| v)
            .collect();
        assert_eq!(rest, others, "dragging {edge:?} moves only it");
        // The drag focused the handle: arrows make it exact.
        let key = match (edge.horizontal(), got > position) {
            (true, true) => "left",
            (true, false) => "right",
            (false, true) => "up",
            (false, false) => "down",
        };
        for _ in 0..got.abs_diff(position) {
            keys(cx, &fx, key);
        }
    }
    assert_eq!(edges(cx, &fx), [32, 24, 480, 360]);
    // Shift moves an edge 10 pixels.
    focus_on(cx, &fx, Target::Edge(Edge::Left));
    keys(cx, &fx, "shift-right");
    assert_eq!(edges(cx, &fx)[0], 42);
    keys(cx, &fx, "shift-left");
    assert_eq!(output(cx, &fx), "Selected: 448 \u{d7} 336 px");
    // Zooming keeps the selection; the zoomed view still maps pixels.
    click(cx, &fx, "crop-zoom-in");
    click(cx, &fx, "crop-zoom-in");
    settle(cx, &fx);
    assert_eq!(read(cx, &fx, |v| v.view_zoom()), 4.);
    assert_eq!(edges(cx, &fx), [32, 24, 480, 360]);
    click(cx, &fx, "crop-fit");
    settle(cx, &fx);
    click(cx, &fx, "crop-save");
    settle(cx, &fx);
    assert!(
        editor(cx, &fx).is_none(),
        "an accepted save closes the editor"
    );
    assert_eq!(fs::read(fx.root.join("screenshot.png")).unwrap(), before);
    let copy = fx.root.join("screenshot - Cropped.png");
    let saved = decode(&copy);
    assert_eq!(saved.dimensions(), (448, 336));
    assert!(
        exact_crop(&saved, 32, 24),
        "the copy holds exactly the selection"
    );
    assert_eq!(saved.get_pixel(10, 80)[3], 128, "alpha survives");
    assert!(listed(cx, &fx).contains(&"screenshot - Cropped.png".to_string()));
    assert_eq!(
        toasts(cx, &fx).last(),
        Some(&(
            ToastKind::Success,
            format!(
                "Saved {}",
                fx.root.join("screenshot - Cropped.png").display()
            )
        ))
    );
}

/// Typed positions commit on Tab (blur) or Enter; invalid text restores
/// the committed value (`image-crop.spec.ts`).
#[gpui_kit::test]
fn pixel_positions_commit_on_blur_or_enter(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx);
    type_field(cx, &fx, Edge::Left, "32", "tab");
    assert_eq!(edges(cx, &fx)[0], 32);
    // Mid-typing text belongs to the field until it commits.
    click(cx, &fx, "crop-field-right");
    keys(
        cx,
        &fx,
        &format!("{} backspace", common::field_chord("ctrl-a")),
    );
    cx.simulate_input(fx.handle, "48");
    settle(cx, &fx);
    assert_eq!(field(cx, &fx, Edge::Right), "48");
    assert_eq!(edges(cx, &fx)[2], W, "nothing commits while typing");
    cx.simulate_input(fx.handle, "0");
    keys(cx, &fx, "tab");
    assert_eq!(edges(cx, &fx)[2], 480);
    type_field(cx, &fx, Edge::Left, "", "tab");
    assert_eq!(field(cx, &fx, Edge::Left), "32", "empty text restores");
    type_field(cx, &fx, Edge::Left, "abc", "enter");
    assert_eq!(field(cx, &fx, Edge::Left), "32", "text restores");
    type_field(cx, &fx, Edge::Right, "470", "enter");
    assert_eq!(output(cx, &fx), "Selected: 438 \u{d7} 384 px");
    // Past the opposite edge clamps to a one-pixel selection.
    type_field(cx, &fx, Edge::Left, "9999", "enter");
    assert_eq!(edges(cx, &fx)[0], 469);
    assert_eq!(field(cx, &fx, Edge::Left), "469");
    click(cx, &fx, "crop-reset");
    settle(cx, &fx);
    assert_eq!(edges(cx, &fx), [0, 0, W, H]);
    assert_eq!(field(cx, &fx, Edge::Left), "0");
}

/// `<input type="number" min="0" max={size} step="1">`: Up/Down and the
/// spin buttons step a pixel field by one and commit at once, within the
/// image, from what is typed.
#[gpui_kit::test]
fn pixel_fields_step_with_arrows_and_spin_buttons(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx);
    focus_on(cx, &fx, Target::Field(Edge::Left));
    keys(cx, &fx, "up up");
    assert_eq!(edges(cx, &fx)[0], 2);
    assert_eq!(field(cx, &fx, Edge::Left), "2");
    keys(cx, &fx, "down down down");
    assert_eq!(edges(cx, &fx)[0], 0, "never below the image");
    assert_eq!(field(cx, &fx, Edge::Left), "0");
    // Typed text is the step's start, and the step commits it.
    keys(
        cx,
        &fx,
        &format!("{} backspace", common::field_chord("ctrl-a")),
    );
    cx.simulate_input(fx.handle, "40");
    keys(cx, &fx, "up");
    assert_eq!(edges(cx, &fx)[0], 41);
    focus_on(cx, &fx, Target::Field(Edge::Right));
    keys(cx, &fx, "up");
    assert_eq!(edges(cx, &fx)[2], W, "never past the image");
    keys(cx, &fx, "down");
    assert_eq!(edges(cx, &fx)[2], W - 1);
    assert_eq!(
        output(cx, &fx),
        format!("Selected: {} \u{d7} {H} px", W - 42)
    );
    // The stacked spin buttons at the field's right (15px wide, 17px tall,
    // inside 8px of padding and the 1px border).
    let b = bounds(cx, &fx, name("crop-field-bottom")).unwrap();
    let spin = point(b.right() - px(16.5), b.bottom() - px(16.));
    let down = spin + point(px(0.), px(4.));
    drag(cx, &fx, down, down);
    drag(cx, &fx, down, down);
    assert_eq!(edges(cx, &fx)[3], H - 2);
    let up = spin - point(px(0.), px(4.));
    drag(cx, &fx, up, up);
    assert_eq!(edges(cx, &fx)[3], H - 1);
    assert_eq!(
        focused(cx, &fx),
        Some(Target::Field(Edge::Bottom)),
        "a spin button focuses its field"
    );
}

/// `image-crop.spec.ts` "corner resize and selection movement": a corner
/// drag sets two edges; the keyboard moves a corner and the selection; a
/// pointer move keeps the size against the image's edge; the saved copy
/// holds exactly the selection.
#[gpui_kit::test]
fn corner_and_move_drags_save_the_selected_pixels(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx);
    let image = bounds(cx, &fx, name("crop-image")).unwrap();
    let corner = bounds(cx, &fx, name("crop-corner-top-left")).unwrap();
    let target = at_pixel(image, 64., 48.);
    drag(cx, &fx, centre(corner), target);
    let (left, top) = pixel_at(image, target);
    assert_eq!(&edges(cx, &fx)[..2], &[left, top]);
    focus_on(
        cx,
        &fx,
        Target::Corner(explorer_gpui::domain::image_crop::Corner::BottomRight),
    );
    keys(cx, &fx, "shift-left shift-up");
    focus_on(cx, &fx, Target::Move);
    keys(cx, &fx, "right shift-down");
    assert_eq!(&edges(cx, &fx)[2..], &[503, 384]);
    let width = 502 - left;
    let height = 374 - top;
    let selection = bounds(cx, &fx, name("crop-move")).unwrap();
    drag(
        cx,
        &fx,
        centre(selection),
        point(image.right() + px(20.), image.bottom() + px(20.)),
    );
    assert_eq!(
        output(cx, &fx),
        format!("Selected: {width} \u{d7} {height} px")
    );
    assert_eq!(
        &edges(cx, &fx)[2..],
        &[W, H],
        "held against the image's edge"
    );
    click(cx, &fx, "crop-save");
    settle(cx, &fx);
    let saved = decode(&fx.root.join("screenshot - Cropped.png"));
    assert_eq!(saved.dimensions(), (width, height));
    assert!(exact_crop(&saved, W - width, H - height));
}

/// Tab cycles through the editor's controls and never leaves it; Enter
/// on Save copy saves (`resizing a zoomed preview keeps crop controls
/// keyboard reachable`).
#[gpui_kit::test]
fn the_keyboard_reaches_every_control_and_stays_inside(cx: &mut TestAppContext) {
    let fx = fixture_sized(cx, 640., 480.);
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 150.));
    settle(cx, &fx);
    open(cx, &fx);
    focus_on(cx, &fx, Target::Edge(Edge::Left));
    keys(cx, &fx, "right");
    assert_eq!(edges(cx, &fx)[0], 1);
    let view = editor(cx, &fx).unwrap();
    let mut seen = Vec::new();
    for _ in 0..30 {
        keys(cx, &fx, "tab");
        let focused = cx
            .update_window(fx.handle, |_, w, cx| view.read(cx).focused(w, cx))
            .unwrap();
        seen.push(focused.expect("focus stays in the editor"));
    }
    for want in [
        Target::Close,
        Target::Move,
        Target::Edge(Edge::Bottom),
        Target::ZoomIn,
        Target::Field(Edge::Top),
        Target::Reset,
        Target::CopyName,
        Target::Cancel,
        Target::Replace,
        Target::Save,
    ] {
        assert!(seen.contains(&want), "{want:?} is reachable: {seen:?}");
    }
    while cx
        .update_window(fx.handle, |_, w, cx| view.read(cx).focused(w, cx))
        .unwrap()
        != Some(Target::Save)
    {
        keys(cx, &fx, "tab");
    }
    // The focused control is shown: the card scrolls it into view.
    let save = bounds(cx, &fx, name("crop-save")).unwrap();
    assert!(
        save.bottom() <= px(480.5) && save.origin.y >= px(0.),
        "{save:?}"
    );
    keys(cx, &fx, "enter");
    assert!(editor(cx, &fx).is_none());
    let saved = decode(&fx.root.join("screenshot - Cropped.png"));
    assert_eq!(saved.dimensions(), (511, 384));
}

// ── Replace and cancel ─────────────────────────────────────────────────────

/// `cancel and explicit replacement`: Replace asks first; Keep editing and
/// Cancel leave the original; Confirm replacement rewrites it in place and
/// the tile's thumbnail and the preview show the crop
/// (`thumbnail-crop-refresh.spec.ts`).
#[gpui_kit::test]
fn replacing_asks_first_and_refreshes_what_shows_the_image(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ViewTiles));
    settle(cx, &fx);
    let source = path(&fx, "screenshot.png");
    let thumb =
        |cx: &mut TestAppContext| cx.update(|cx| ui::thumbnails::ready_for_path(&source, cx));
    wait_for(cx, &fx, "the original thumbnail", |cx| {
        thumb(cx).iter().any(|t| centre_rgb(t)[0] > 150)
    });
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_preview_pane = true));
    let before = fs::read(fx.root.join("screenshot.png")).unwrap();
    open(cx, &fx);
    let aspect = |cx: &mut TestAppContext| {
        bounds(cx, &fx, name("preview-image"))
            .map(|b| f32::from(b.size.width) / f32::from(b.size.height))
    };
    keys(cx, &fx, "escape");
    wait_for(cx, &fx, "the original preview", |cx| {
        aspect(cx).is_some_and(|a| (a - 512. / 384.).abs() < 0.02)
    });
    open(cx, &fx);
    type_field(cx, &fx, Edge::Left, "200", "enter");
    click(cx, &fx, "crop-replace");
    settle(cx, &fx);
    assert!(read(cx, &fx, |v| v.confirming()));
    let confirm = texts_in(cx, &fx, "crop-confirm-group").join("");
    assert!(
        confirm.contains("screenshot.png") && confirm.contains("This changes the original image."),
        "{confirm:?}"
    );
    click(cx, &fx, "crop-keep-editing");
    settle(cx, &fx);
    assert!(!read(cx, &fx, |v| v.confirming()));
    assert_eq!(fs::read(fx.root.join("screenshot.png")).unwrap(), before);
    click(cx, &fx, "crop-cancel");
    settle(cx, &fx);
    assert!(editor(cx, &fx).is_none());
    assert_eq!(fs::read(fx.root.join("screenshot.png")).unwrap(), before);
    open(cx, &fx);
    type_field(cx, &fx, Edge::Left, "200", "enter");
    click(cx, &fx, "crop-replace");
    click(cx, &fx, "crop-confirm");
    settle(cx, &fx);
    assert!(editor(cx, &fx).is_none());
    let replaced = decode(&fx.root.join("screenshot.png"));
    assert_eq!(replaced.dimensions(), (312, 384));
    assert!(exact_crop(&replaced, 200, 0));
    assert!(!fx.root.join("screenshot - Cropped.png").exists());
    // The preview shows the replaced image.
    wait_for(cx, &fx, "the cropped preview", |cx| {
        aspect(cx).is_some_and(|a| (a - 312. / 384.).abs() < 0.02)
    });
    // The tile's thumbnail follows the new pixels: its centre is now in
    // the blue half. No watcher event fires here (ManualWatcher): the
    // save's own publication refreshes it (#1267).
    wait_for(cx, &fx, "the cropped thumbnail", |cx| {
        thumb(cx).iter().any(|t| centre_rgb(t)[2] > 150)
    });
}

/// `@media (max-width: 700px)`: "Selected:" follows the pixel fields
/// instead of sitting at the row's end, and a wheel over a zoomed image
/// already panned to its edge scrolls the card instead.
#[gpui_kit::test]
fn narrow_rows_and_wheel_chaining_follow_the_browser(cx: &mut TestAppContext) {
    let fx = fixture_sized(cx, 640., 480.);
    open(cx, &fx);
    let bottom = bounds(cx, &fx, name("crop-field-bottom")).unwrap();
    let output = bounds(cx, &fx, name("crop-output")).unwrap();
    assert!(
        (output.origin.x - bottom.right() - px(8.)).abs() < px(0.5),
        "{bottom:?} {output:?}"
    );
    click(cx, &fx, "crop-zoom-in");
    settle(cx, &fx);
    let stage = bounds(cx, &fx, name("crop-stage")).unwrap();
    // Scrolling down pans the image to its edge, then scrolls the card.
    for _ in 0..20 {
        wheel(cx, &fx, stage.center(), point(px(0.), px(-200.)));
    }
    settle(cx, &fx);
    let after = bounds(cx, &fx, name("crop-stage")).unwrap();
    assert!(
        after.origin.y < stage.origin.y,
        "the card scrolled: {stage:?} → {after:?}"
    );
}

/// The picture the editor shows while the original is captured comes from
/// the app's image cache; closing the editor evicts it, so a preview opened
/// after a Replace decodes the new pixels, not the cached original.
#[gpui_kit::test]
fn a_replaced_image_is_not_served_from_the_opening_picture(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let source = path(&fx, "screenshot.png");
    let release = fx.crop.hold_capture();
    select(cx, &fx, "sc");
    cx.dispatch_action(fx.handle, Run::keys(CommandId::CropImage));
    pump(cx, &fx);
    assert!(bounds(cx, &fx, name("crop-provisional")).is_some());
    release.send(Ok(())).unwrap();
    settle(cx, &fx);
    type_field(cx, &fx, Edge::Left, "200", "enter");
    click(cx, &fx, "crop-replace");
    click(cx, &fx, "crop-confirm");
    settle(cx, &fx);
    assert!(editor(cx, &fx).is_none());
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_preview_pane = true));
    let resource = source.to_string();
    wait_for(
        cx,
        &fx,
        "the preview's picture of the replaced file",
        |cx| {
            cx.update_window(fx.handle, |_, w, cx| {
                match w
                    .get_asset::<explorer_gpui::ui::preview::picture::PreviewPicture>(&resource, cx)
                {
                    Some(Ok(image)) => {
                        assert_eq!(image.size(0).width.0, 312, "the cached original was served");
                        true
                    }
                    _ => false,
                }
            })
            .unwrap()
        },
    );
}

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

/// The centre pixel's RGB (the frame is BGRA).
fn centre_rgb(image: &gpui_kit::RenderImage) -> [u8; 3] {
    let size = image.size(0);
    let (w, h) = (size.width.0 as usize, size.height.0 as usize);
    let bytes = image.as_bytes(0).expect("frame");
    let i = ((h / 2) * w + w / 2) * 4;
    [bytes[i + 2], bytes[i + 1], bytes[i]]
}

// ── Held work ──────────────────────────────────────────────────────────────

/// `an accepted save keeps modal input ownership through Escape and
/// settles once`: while the save runs, Escape, Cancel and the palette do
/// nothing; a refused save shows its error in the still-open editor.
#[gpui_kit::test]
fn a_running_save_holds_the_editor_and_settles_once(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx);
    let release = fx.crop.hold_save();
    click(cx, &fx, "crop-save");
    pump(cx, &fx);
    assert_eq!(read(cx, &fx, |v| v.phase()), Phase::Saving);
    assert!(texts_in(cx, &fx, "image-editor").contains(&"Saving crop\u{2026}".to_string()));
    keys_held(cx, &fx, "escape");
    click(cx, &fx, "crop-cancel");
    pump(cx, &fx);
    keys_held(cx, &fx, "ctrl-shift-p");
    assert!(editor(cx, &fx).is_some(), "the save keeps the editor");
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_none()),
        "no palette"
    );
    click(cx, &fx, "crop-save");
    pump(cx, &fx);
    release
        .send(Err("Held native save refused for this fixture".into()))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(fx.crop.saves(), 1, "one save");
    assert_eq!(
        texts_in(cx, &fx, "crop-error"),
        ["Held native save refused for this fixture"]
    );
    assert_eq!(read(cx, &fx, |v| v.phase()), Phase::Editing);
    assert!(!fx.root.join("screenshot - Cropped.png").exists());
    click(cx, &fx, "crop-cancel");
    settle(cx, &fx);
    assert!(editor(cx, &fx).is_none());
    keys(cx, &fx, "ctrl-shift-p");
    assert!(fx.ws.read_with(cx, |ws, _| ws.picker().is_some()));
}

/// `palette editor owns input and can cancel while immutable capture is
/// pending`: the provisional view says it is loading, offers no handles
/// or save, and Cancel closes it; the late capture changes nothing.
#[gpui_kit::test]
fn a_pending_capture_shows_loading_and_can_be_cancelled(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let release = fx.crop.hold_capture();
    select(cx, &fx, "sc");
    cx.dispatch_action(fx.handle, Run::keys(CommandId::CropImage));
    pump(cx, &fx);
    assert_eq!(read(cx, &fx, |v| v.phase()), Phase::Loading);
    assert_eq!(
        texts_in(cx, &fx, "crop-loading-status"),
        ["Loading original image\u{2026}"]
    );
    assert!(
        bounds(cx, &fx, name("crop-edge-left")).is_none(),
        "no handles"
    );
    // #982: the already loaded picture shows at once, inside the stage.
    let stage = bounds(cx, &fx, name("crop-loading")).unwrap();
    let picture = bounds(cx, &fx, name("crop-provisional")).expect("provisional picture");
    assert!(stage.contains(&picture.center()) && picture.size.width > px(100.));
    click(cx, &fx, "crop-save");
    pump(cx, &fx);
    assert_eq!(
        read(cx, &fx, |v| v.phase()),
        Phase::Loading,
        "Save is disabled"
    );
    click(cx, &fx, "crop-cancel");
    pump(cx, &fx);
    assert!(editor(cx, &fx).is_none());
    release.send(Err("Held source capture".into())).unwrap();
    settle(cx, &fx);
    assert!(editor(cx, &fx).is_none());
    assert_eq!(fx.crop.saves(), 0);
}

/// A capture that fails shows its reason in the editor, which still closes.
#[gpui_kit::test]
fn a_failed_capture_is_reported(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("screenshot.png"), b"not a png").unwrap();
    open(cx, &fx);
    assert_eq!(read(cx, &fx, |v| v.phase()), Phase::Editing);
    assert!(read(cx, &fx, |v| v.rect()).is_none());
    assert_eq!(texts_in(cx, &fx, "crop-error").len(), 1);
    assert!(
        bounds(cx, &fx, name("crop-stage")).is_none(),
        "no picture, no stage"
    );
    assert!(bounds(cx, &fx, name("crop-save")).is_some());
    click(cx, &fx, "crop-save");
    settle(cx, &fx);
    assert_eq!(fx.crop.saves(), 0, "nothing to save");
    click(cx, &fx, "crop-cancel");
    settle(cx, &fx);
    assert!(editor(cx, &fx).is_none());
}

// ── Layout ─────────────────────────────────────────────────────────────────

/// PIX-4(b), `crop-editor-narrow` of parity run 2026-12-14-125409 (900x700
/// at 140%): the card overflows, so its classic scrollbar takes an 8px
/// gutter from the content as soon as the editor opens: the WebView's close
/// button ends 16px + the gutter inside the card, where GPUI's content ran
/// 11px further right (the gutter came from the last frame's overflow, and
/// the opening frame had none).
#[gpui_kit::test]
fn an_overflowing_card_opens_with_its_scrollbar_gutter(cx: &mut TestAppContext) {
    let fx = fixture_sized(cx, 900., 700.);
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 140.));
    settle(cx, &fx);
    let release = fx.crop.hold_capture();
    select(cx, &fx, "sc");
    cx.dispatch_action(fx.handle, Run::keys(CommandId::CropImage));
    pump(cx, &fx);
    assert_eq!(read(cx, &fx, |v| v.phase()), Phase::Loading);
    // The capture lands. The one frame that lays the loaded card out
    // (nothing redraws an idle editor after it) already draws the bar, so
    // it must also give the overflowing card the bar's gutter
    // (crop-editor-narrow, PIX-4(b): the content ran 11px wider).
    release.send(Ok(())).unwrap();
    cx.executor().allow_parking();
    for _ in 0..2000 {
        cx.run_until_parked();
        if read(cx, &fx, |v| v.phase()) != Phase::Loading {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let card = bounds(cx, &fx, name("image-editor")).unwrap();
    let close = bounds(cx, &fx, name("crop-close")).unwrap();
    let inset = f32::from(card.right() - close.right()) / 1.4;
    // 16px padding and the 8px gutter inside the card's 1px border.
    assert!(
        (inset - (16. + 8. + 1. / 1.4)).abs() < 0.6,
        "the close button ends {inset}px inside the card"
    );
}

/// `fit has no scroll overflow`: at each window size and app zoom the
/// fitted image sits inside the stage, Save copy can be shown inside the
/// window, and the card's controls and texts obey the layout invariants.
#[gpui_kit::test]
fn the_editor_fits_every_window_and_zoom(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx);
    let classify = |id: &str| -> Option<Role> {
        match id {
            // The card is the scope; its scrollbar's strip is inside it.
            "crop-stage" => Some(Role::Clip),
            "crop-image" => Some(Role::Image),
            "crop-dimensions" | "crop-footer" | "crop-zoom" => Some(Role::Container),
            id if id.starts_with("crop-field-")
                || matches!(
                    id,
                    "crop-zoom-out"
                        | "crop-fit"
                        | "crop-zoom-in"
                        | "crop-reset"
                        | "crop-copy-name"
                        | "crop-cancel"
                        | "crop-replace"
                        | "crop-save"
                        | "crop-output"
                        | "crop-hint"
                        | "crop-note"
                        | "crop-error"
                        | "crop-close"
                        | "image-editor-title"
                        | "image-editor-subtitle"
                ) =>
            {
                Some(Role::Item)
            }
            _ => None,
        }
    };
    for zoom in [100u32, 150] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        for (w, h) in [(1280., 900.), (640., 480.), (320., 640.)] {
            cx.simulate_window_resize(fx.handle, size(px(w), px(h)));
            settle(cx, &fx);
            let context = format!("{w}x{h} at {zoom}%");
            let stage = bounds(cx, &fx, name("crop-stage")).unwrap();
            let image = bounds(cx, &fx, name("crop-image")).unwrap();
            assert!(
                image.origin.x >= stage.origin.x - px(0.5)
                    && image.right() <= stage.right() + px(0.5)
                    && image.origin.y >= stage.origin.y - px(0.5)
                    && image.bottom() <= stage.bottom() + px(0.5),
                "{context}: fitted image {image:?} inside the stage {stage:?}"
            );
            let card = bounds(cx, &fx, name("image-editor")).unwrap();
            assert!(
                card.origin.x >= px(0.) && card.right() <= px(w + 0.5),
                "{context}: card {card:?} inside the window"
            );
            assert!(card.size.height <= px(h), "{context}: card {card:?} fits");
            // A card that scrolls gives its scrollbar a gutter beside the
            // padding, as a classic scrollbar takes its width from the
            // content box.
            let strip = cx
                .update_window(fx.handle, |_, w, _| {
                    w.within("image-editor-vbar")
                        .try_find("scrollbar-strip")
                        .map(|e| e.bounds())
                })
                .unwrap();
            if let Some(strip) = strip {
                let scale = zoom as f32 / 100.;
                // `@media (max-width: 480px)` reads the window, not the zoom.
                let pad = if w <= 480. { 12. } else { 16. } * scale;
                let footer = bounds(cx, &fx, name("crop-footer")).unwrap();
                assert!(
                    (strip.origin.x - footer.right() - px(pad)).abs() < px(0.5),
                    "{context}: {footer:?} keeps {pad}px from the scrollbar {strip:?} in {card:?}"
                );
            }
            let s = cx
                .update_window(fx.handle, |_, win, _| {
                    let content = layout::Rect::of(card);
                    layout::collect(
                        win,
                        "crop editor",
                        &["image-editor"],
                        content,
                        Axis::Y,
                        classify,
                    )
                })
                .unwrap();
            assert!(
                s.nodes.len() > 8 && !s.texts.is_empty(),
                "{context}: collected"
            );
            layout::assert_clean(&s, &context);
        }
    }
}

fn input(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn pointer(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>, held: bool) {
    input(
        cx,
        fx,
        gpui_kit::MouseMoveEvent {
            position: at,
            pressed_button: held.then_some(gpui_kit::MouseButton::Left),
            modifiers: Default::default(),
        }
        .to_platform_input(),
    );
}

fn wheel(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>, delta: Point<Pixels>) {
    input(
        cx,
        fx,
        gpui_kit::ScrollEvent {
            position: at,
            delta: gpui_kit::ScrollDelta::Pixels(delta),
            modifiers: Default::default(),
            touch_phase: gpui_kit::TouchPhase::Moved,
            source: Default::default(),
        }
        .to_platform_input(),
    );
}

/// `dialog scrolling during a held crop drag preserves image coordinates`:
/// the card scrolls under a held edge drag; the release still maps to the
/// pixel under the pointer.
#[gpui_kit::test]
fn scrolling_during_a_held_drag_keeps_image_coordinates(cx: &mut TestAppContext) {
    let fx = fixture_sized(cx, 640., 480.);
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 150.));
    settle(cx, &fx);
    open(cx, &fx);
    let handle = bounds(cx, &fx, name("crop-edge-top")).unwrap();
    pointer(cx, &fx, centre(handle), false);
    input(
        cx,
        &fx,
        gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Left,
            position: centre(handle),
            modifiers: Default::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    let before = bounds(cx, &fx, name("crop-image")).unwrap();
    let card = bounds(cx, &fx, name("image-editor")).unwrap();
    wheel(
        cx,
        &fx,
        point(card.center().x, card.bottom() - px(20.)),
        point(px(0.), px(-45.)),
    );
    let image = bounds(cx, &fx, name("crop-image")).unwrap();
    assert!(
        image.origin.y < before.origin.y,
        "the card scrolled: {before:?} → {image:?}"
    );
    let to = at_pixel(image, 256., 100.);
    pointer(cx, &fx, to, true);
    input(
        cx,
        &fx,
        gpui_kit::MouseUpEvent {
            button: gpui_kit::MouseButton::Left,
            position: to,
            modifiers: Default::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
    assert_eq!(edges(cx, &fx)[1], pixel_at(image, to).1);
    assert!(edges(cx, &fx)[1].abs_diff(100) <= 1);
}

/// A zoomed view panned with the wheel still maps the pointer to the
/// pixel under it, and Fit brings the whole image back.
#[gpui_kit::test]
fn a_zoomed_and_panned_view_maps_pointer_pixels(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx);
    type_field(cx, &fx, Edge::Left, "32", "enter");
    click(cx, &fx, "crop-zoom-in");
    click(cx, &fx, "crop-zoom-in");
    settle(cx, &fx);
    let stage = bounds(cx, &fx, name("crop-stage")).unwrap();
    let zoomed = bounds(cx, &fx, name("crop-image")).unwrap();
    assert!(
        zoomed.size.width > stage.size.width,
        "4x overflows the stage"
    );
    // Pan right a little and down to the left handle's middle, as
    // `scrollIntoViewIfNeeded` does in the WebView spec.
    let handle = bounds(cx, &fx, name("crop-edge-left")).unwrap();
    let down = (handle.center().y - stage.center().y).round();
    wheel(cx, &fx, stage.center(), point(px(-60.), -down));
    let image = bounds(cx, &fx, name("crop-image")).unwrap();
    assert_eq!(image.origin.x, zoomed.origin.x - px(60.));
    assert_eq!(image.origin.y, zoomed.origin.y - down);
    assert_eq!(edges(cx, &fx)[0], 32, "panning changes no edge");
    let handle = bounds(cx, &fx, name("crop-edge-left")).unwrap();
    let to = point(at_pixel(image, 40., 0.).x, centre(handle).y);
    drag(cx, &fx, centre(handle), to);
    assert_eq!(edges(cx, &fx)[0], pixel_at(image, to).0);
    assert!(edges(cx, &fx)[0].abs_diff(40) <= 1);
    click(cx, &fx, "crop-fit");
    settle(cx, &fx);
    let fitted = bounds(cx, &fx, name("crop-image")).unwrap();
    let stage = bounds(cx, &fx, name("crop-stage")).unwrap();
    assert!(fitted.origin.x >= stage.origin.x && fitted.right() <= stage.right());
}

/// The editor's buttons take Enter and Space as `<button>`s do
/// (`domain::button_keys`): Enter presses on its press and each repeat,
/// never again on its release; Space presses once, on its release.
#[gpui_kit::test]
fn the_editor_buttons_press_on_enter_and_on_spaces_release(cx: &mut TestAppContext) {
    let fx = fixture_sized(cx, 640., 480.);
    open(cx, &fx);
    let zoom = |cx: &mut TestAppContext| read(cx, &fx, |v| v.view_zoom());
    let start = zoom(cx);
    focus_on(cx, &fx, Target::ZoomIn);
    key_event(cx, &fx, true, "space", false);
    key_event(cx, &fx, true, "space", true);
    assert_eq!(zoom(cx), start, "Space's press only arms it");
    key_event(cx, &fx, false, "space", false);
    let once = zoom(cx);
    assert!(once > start, "Space's release pressed it");
    key_event(cx, &fx, false, "space", false);
    assert_eq!(zoom(cx), once, "once");
    key_event(cx, &fx, true, "enter", false);
    let twice = zoom(cx);
    assert!(twice > once, "Enter's press pressed it");
    key_event(cx, &fx, false, "enter", false);
    assert_eq!(zoom(cx), twice, "Enter's release pressed nothing");
    // A modifier leaves the key to shortcuts (`isNativeControlActivation`).
    for chord in ["ctrl-enter", "shift-enter", "alt-space", "shift-space"] {
        key_event(cx, &fx, true, chord, false);
        key_event(cx, &fx, false, chord, false);
        assert_eq!(zoom(cx), twice, "{chord} is not the button's");
    }
}

/// Review round 4: Space armed on a button that then loses focus presses
/// nothing on its release, focus back or not (`ButtonKeys::focus`).
#[gpui_kit::test]
fn a_space_armed_on_a_blurred_editor_button_presses_nothing(cx: &mut TestAppContext) {
    let fx = fixture_sized(cx, 640., 480.);
    open(cx, &fx);
    let zoom = |cx: &mut TestAppContext| read(cx, &fx, |v| v.view_zoom());
    let start = zoom(cx);
    focus_on(cx, &fx, Target::ZoomIn);
    key_event(cx, &fx, true, "space", false);
    keys(cx, &fx, "tab");
    assert_ne!(focused(cx, &fx), Some(Target::ZoomIn));
    focus_on(cx, &fx, Target::ZoomIn);
    key_event(cx, &fx, false, "space", false);
    assert_eq!(zoom(cx), start, "the blur disarmed it");
}

/// AUD-7 (`modal.css:119-135`, `modal-shake`): the error message shakes
/// as it appears, 4px left, right, left, right over 300 ms, then rests;
/// under reduced motion it never moves.
#[gpui_kit::test]
fn the_error_message_shakes_as_it_appears(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("screenshot.png"), b"not a png").unwrap();
    cx.update(|cx| cx.set_reduce_motion(false));
    open(cx, &fx);
    let at = |cx: &mut TestAppContext, ms: u64| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
        f32::from(
            bounds(cx, &fx, name("crop-error"))
                .expect("the error")
                .left(),
        )
    };
    let rest = at(cx, 0);
    let left = at(cx, 60) - rest;
    let right = at(cx, 60) - rest;
    assert!((left + 4.).abs() < 0.1, "20%: {left}");
    assert!((right - 4.).abs() < 0.1, "40%: {right}");
    assert_eq!(at(cx, 300), rest, "it rests");
    click(cx, &fx, "crop-cancel");
    settle(cx, &fx);
    cx.update(|cx| cx.set_reduce_motion(true));
    open(cx, &fx);
    assert_eq!(at(cx, 0), rest);
    assert_eq!(at(cx, 60), rest, "reduced motion: still");
}

/// KIT-B-R4: the editor's buttons are `modal.css`'s `.btn` in the crop
/// sizes (`ImageCropEditor.svelte`): a primary button hovers to
/// `--accent-dark`, and a focused one shows the `:focus-visible` outline
/// 1px outside its border, not a border drawn inside it.
#[gpui_kit::test]
fn the_editor_buttons_are_the_dialog_buttons(cx: &mut TestAppContext) {
    use common::paint::{painted_quads, same, top_paint, Paint};
    use explorer_gpui::ui::theme::{hsla, Tokens};
    let fx = fixture(cx);
    open(cx, &fx);
    let t = cx.update(|cx| Tokens::get(cx).t);
    let save = bounds(cx, &fx, name("crop-save")).unwrap();
    assert_eq!(
        save.size.height,
        px(32.),
        "`.crop-actions .btn` is 32px tall"
    );
    let fill_at = |cx: &mut TestAppContext, p: Point<Pixels>| {
        let (quads, scale) = painted_quads(cx, fx.handle);
        top_paint(&quads, scale, point(f32::from(p.x), f32::from(p.y)))
    };
    let inside = point(save.origin.x + px(6.), save.center().y);
    cx.update_window(fx.handle, |_, w, cx| w.hover(name("crop-save"), cx))
        .unwrap();
    settle(cx, &fx);
    let hovered = match fill_at(cx, inside) {
        Some(Paint::Solid(c)) => c,
        other => panic!("the hovered Save is a solid fill: {other:?}"),
    };
    assert!(
        same(hovered, hsla(t.accent_dark.over(t.background))),
        "Save hovers to --accent-dark: {hovered:?}"
    );
    focus_on(cx, &fx, Target::Save);
    settle(cx, &fx);
    let save = bounds(cx, &fx, name("crop-save")).unwrap();
    let ring = point(save.origin.x - px(2.), save.center().y);
    match fill_at(cx, ring) {
        Some(Paint::Solid(c)) => assert!(
            same(c, hsla(t.focus_stroke)),
            "the ring sits 1px outside the border: {c:?}"
        ),
        other => panic!("the focused Save shows its ring: {other:?}"),
    }
}
