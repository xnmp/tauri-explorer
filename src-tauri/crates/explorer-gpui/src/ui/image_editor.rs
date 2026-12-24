//! "Crop Image…" (`ImageCropEditor.svelte`, `ImageCropCanvas.svelte`;
//! #681, #982): the core image editor. One opening owns its capture; the
//! crop is chosen on the image (edge sliders, corners, dragging the
//! selection), by keys on a focused handle, or by typing pixel positions,
//! and saved as a copy beside the original or, once confirmed, in its
//! place (`model::image_crop`).
//!
//! - While the immutable capture is read the file's own picture shows as a
//!   provisional preview with "Loading original image…"; nothing can be
//!   saved until the capture and its dimensions are in (#982).
//! - The canvas lays itself out in the frame that measures it
//!   (`preview::fit::fit_to_bounds`): the image fits the stage, never
//!   enlarged, and the view zoom doubles it up to 8×, panned with the
//!   wheel. Pointer positions map through the image's own laid-out bounds,
//!   refreshed every frame, so app zoom, panning and dialog scrolling are
//!   applied once (`cropPixelPoint`).
//! - The editor is modal: commands do not reach the window behind it, and
//!   while an accepted save is pending Escape, Cancel and the close button
//!   do nothing until it settles. A save publishes independently of the
//!   editor (the listing refresh and the toast land even if it closed).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::image_crop::{
    self as crop, Corner, CropRect, Destination, Edge, Grip, Phase, PixelSize, Session,
};
use crate::domain::toast::ToastKind;
use crate::domain::wire;
use crate::model::image_crop::{Capture, SaveRequest};
use crate::ui::actions::Run;
use crate::ui::app_state::AppState;
use crate::ui::button::{self, Family, Kind, Unavailable as _};
use crate::ui::keyed;
use crate::ui::preview::fit::fit_to_bounds;
use crate::ui::settings::{DialogEvent, RADIUS_LG, RADIUS_SM};
use crate::ui::theme::{hsla, Tokens};
use crate::ui::tooltip::TooltipExt as _;

/// `.crop-editor`'s widest card.
const CARD_WIDTH: f32 = 960.;
/// The stage's tallest box (`--crop-stage-height`).
const STAGE_HEIGHT: f32 = 460.;
const STAGE_MIN: f32 = 120.;
/// A handle's square hit area, centred on its edge or corner.
const HANDLE: f32 = 28.;

/// Tab / Shift+Tab inside the editor: its own order (the WebView's DOM
/// order over the enabled controls). Bound in the editor's context, so
/// they win over the window's focus traversal.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = image_editor, no_json)]
pub struct FocusNext;

#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = image_editor, no_json)]
pub struct FocusPrev;

const CONTEXT: &str = "ImageEditor";

/// Registers the editor's Tab bindings (`ui::init`).
pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, Some(CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrev, Some(CONTEXT)),
    ]);
}

/// Something in the editor that takes the keyboard, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Close,
    Move,
    Edge(Edge),
    Corner(Corner),
    ZoomOut,
    Fit,
    ZoomIn,
    Field(Edge),
    Reset,
    CopyName,
    Cancel,
    Replace,
    Save,
    KeepEditing,
    Confirm,
}

struct Gesture {
    grip: Grip,
    origin: (f64, f64),
    rect: CropRect,
}

/// What this frame measured: the image's window bounds.
#[derive(Clone, Copy, Default)]
struct Geometry {
    image: Option<Bounds<Pixels>>,
    /// The content's overflow past the stage (the pan's range).
    overflow: Size<Pixels>,
}

pub struct ImageEditorView {
    /// The opening's file (wire path) and name, frozen at opening.
    source: String,
    name: String,
    session: Session,
    capture: Option<Capture>,
    picture: Option<Arc<RenderImage>>,
    confirm: bool,
    zoom: f32,
    pan: Point<Pixels>,
    gesture: Option<Gesture>,
    geometry: Rc<Cell<Geometry>>,
    hover: bool,
    focus: FocusHandle,
    handles: HashMap<Target, FocusHandle>,
    fields: Vec<(Edge, Entity<InputState>)>,
    copy_name: Entity<InputState>,
    scroll: ScrollHandle,
    _subs: Vec<Subscription>,
    /// Active contributed SDK v4 image editor tool id (`None` = built-in Crop).
    active_tool: Option<String>,
    /// Live embedded surface for `active_tool`, if any.
    tool_surface: Option<(
        String,
        Entity<crate::ui::plugin_surface::PluginSurfaceView>,
        Subscription,
    )>,
}

impl EventEmitter<DialogEvent> for ImageEditorView {}

impl Focusable for ImageEditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ImageEditorView {
    pub fn new(source: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_with_tool(source, None, window, cx)
    }

    pub fn new_with_tool(
        source: String,
        initial_tool: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = wire::display(crate::domain::paths::basename(&source));
        let focus = cx.focus_handle();
        let mut handles = HashMap::new();
        for target in [
            Target::Close,
            Target::Move,
            Target::ZoomOut,
            Target::Fit,
            Target::ZoomIn,
            Target::Reset,
            Target::Cancel,
            Target::Replace,
            Target::Save,
            Target::KeepEditing,
            Target::Confirm,
        ]
        .into_iter()
        .chain(Edge::ALL.map(Target::Edge))
        .chain(Corner::ALL.map(Target::Corner))
        {
            handles.insert(target, cx.focus_handle());
        }
        let mut subs = Vec::new();
        let fields: Vec<(Edge, Entity<InputState>)> = Edge::ALL
            .into_iter()
            .map(|edge| {
                let field = cx.new(|cx| InputState::new(window, cx));
                subs.push(cx.subscribe_in(
                    &field,
                    window,
                    move |this: &mut Self, _, ev: &InputEvent, w, cx| match ev {
                        InputEvent::Blur | InputEvent::PressEnter { .. } => {
                            this.commit_field(edge, w, cx)
                        }
                        _ => {}
                    },
                ));
                (edge, field)
            })
            .collect();
        let copy_name = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(crop::cropped_copy_name(&name), window, cx);
            state
        });
        subs.push(cx.subscribe_in(
            &copy_name,
            window,
            |_: &mut Self, _, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    cx.notify();
                }
            },
        ));
        focus.focus(window, cx);
        let mut view = Self {
            source,
            name,
            session: Session::default(),
            capture: None,
            picture: None,
            confirm: false,
            zoom: 1.,
            pan: Point::default(),
            gesture: None,
            geometry: Rc::default(),
            hover: false,
            focus,
            handles,
            fields,
            copy_name,
            scroll: ScrollHandle::new(),
            _subs: subs,
            active_tool: None,
            tool_surface: None,
        };
        view.load(window, cx);
        if let Some(tool_id) = initial_tool {
            view.select_tool(Some(tool_id), window, cx);
        }
        view
    }

    fn source_format(&self) -> &'static str {
        if let Some(c) = &self.capture {
            return c.format;
        }
        let lower = self.name.to_ascii_lowercase();
        if lower.ends_with(".png") {
            "PNG"
        } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
            "JPEG"
        } else if lower.ends_with(".webp") {
            "WebP"
        } else if lower.ends_with(".avif") {
            "AVIF"
        } else if lower.ends_with(".gif") {
            "GIF"
        } else {
            "IMAGE"
        }
    }

    /// Switches between the built-in Crop tool (`None`) and a contributed SDK v4
    /// image editor tool (`Some(tool_id)`).
    pub fn select_tool(
        &mut self,
        tool_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_tool == tool_id {
            return;
        }
        if let Some((_, prev, _)) = self.tool_surface.take() {
            prev.update(cx, |s, cx| s.notify_closed(cx));
        }
        self.active_tool = None;
        let Some(tid) = tool_id else {
            cx.notify();
            return;
        };
        let format = self.source_format();
        let Some((package_id, package_name, decl)) =
            crate::ui::plugins::find_image_editor_tool(&tid, cx)
        else {
            cx.notify();
            return;
        };
        if !decl.matches_format(format) {
            cx.notify();
            return;
        }
        let directory = crate::domain::paths::parent(&self.source);
        let size = self.session.size;
        let context = explorer_platform::installed_plugins::ui_protocol::UiContext {
            directory,
            selection: vec![
                explorer_platform::installed_plugins::ui_protocol::SelectedEntry {
                    path: self.source.clone(),
                    name: self.name.clone(),
                    kind: explorer_platform::installed_plugins::ui_protocol::EntryKind::File,
                },
            ],
            picks: Vec::new(),
            image_editor: Some(
                explorer_platform::installed_plugins::ui_protocol::ImageEditorContext {
                    source_path: self.source.clone(),
                    format: format.to_string(),
                    width: size.map(|s| s.width),
                    height: size.map(|s| s.height),
                },
            ),
            params: serde_json::Value::Null,
        };
        let origin = crate::ui::mutations::session(window, cx).client.to_string();
        let surface = cx.new(|cx| {
            crate::ui::plugin_surface::PluginSurfaceView::new_embedded(
                package_id,
                package_name,
                decl.surface_id,
                decl.title,
                origin,
                context,
                window,
                cx,
            )
        });
        let sub = cx.subscribe_in(
            &surface,
            window,
            |this, _, ev: &DialogEvent, _, cx| match ev {
                DialogEvent::PluginEffects {
                    package_id,
                    effects,
                } => cx.emit(DialogEvent::PluginEffects {
                    package_id: package_id.clone(),
                    effects: effects.clone(),
                }),
                DialogEvent::Close => this.close(cx),
                other => cx.emit(other.clone()),
            },
        );
        self.active_tool = Some(tid.clone());
        self.tool_surface = Some((tid, surface, sub));
        cx.notify();
    }

    /// The contributed tool's surface, while one is chosen.
    pub(super) fn tool_surface(
        &self,
    ) -> Option<&Entity<crate::ui::plugin_surface::PluginSurfaceView>> {
        self.tool_surface.as_ref().map(|(_, surface, _)| surface)
    }

    // ── Accessors for tests ──────────────────────────────────────────────

    #[cfg(any(test, feature = "test-support"))]
    pub fn phase(&self) -> Phase {
        self.session.phase
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn rect(&self) -> Option<CropRect> {
        self.session.rect
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn size(&self) -> Option<PixelSize> {
        self.session.size
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn error(&self) -> Option<&str> {
        self.session.error.as_deref()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn view_zoom(&self) -> f32 {
        self.zoom
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn confirming(&self) -> bool {
        self.confirm
    }

    /// The target holding the keyboard, if any.
    pub fn focused(&self, window: &Window, cx: &App) -> Option<Target> {
        self.order(cx)
            .into_iter()
            .chain([Target::Close])
            .find(|t| self.target_focus(*t, cx).contains_focused(window, cx))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn field_text(&self, edge: Edge, cx: &App) -> String {
        self.field(edge).read(cx).value().to_string()
    }

    // ── Capture ──────────────────────────────────────────────────────────

    fn load(&self, window: &mut Window, cx: &mut Context<Self>) {
        let capture = AppState::get(cx).image_crop.capture(self.source.clone());
        let capture = crate::ui::mutations::tracked(capture, cx);
        let window_handle = window.window_handle();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let result = capture.await;
            let decoded = match &result {
                Ok(c) => {
                    let bytes = c.preview.as_ref().clone();
                    let job = cx.background_executor().spawn(async move {
                        crate::model::picture::contained(|| crate::model::picture::decode(bytes))
                            .map(|frames| Arc::new(RenderImage::new(frames)))
                    });
                    Some(job.await)
                }
                Err(_) => None,
            };
            cx.update_window(window_handle, |_, window, cx| {
                this.update(cx, |this, cx| {
                    match (result, decoded) {
                        (Ok(capture), Some(Ok(picture))) => {
                            this.session.loaded(capture.size);
                            this.capture = Some(capture);
                            this.picture = Some(picture);
                        }
                        (Ok(_), _) => this
                            .session
                            .failed("This image could not be displayed for cropping".into()),
                        (Err(e), _) => this.session.failed(e),
                    }
                    this.sync_fields(window, cx);
                    cx.notify();
                })
                .ok();
            })
            .ok();
        })
        .detach();
    }

    // ── Editing ──────────────────────────────────────────────────────────

    fn busy(&self) -> bool {
        matches!(self.session.phase, Phase::Loading | Phase::Saving)
    }

    /// The canvas handles and the pixel fields take input.
    fn editable(&self) -> bool {
        !self.busy() && !self.confirm && self.session.rect.is_some()
    }

    fn field(&self, edge: Edge) -> &Entity<InputState> {
        &self
            .fields
            .iter()
            .find(|(e, _)| *e == edge)
            .expect("a field per edge")
            .1
    }

    fn target_focus(&self, target: Target, cx: &App) -> FocusHandle {
        match target {
            Target::Field(edge) => self.field(edge).focus_handle(cx),
            Target::CopyName => self.copy_name.focus_handle(cx),
            t => self.handles[&t].clone(),
        }
    }

    /// Shows the crop in every pixel field the user is not typing in:
    /// intermediate text belongs to the field until blur or Enter.
    fn sync_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rect) = self.session.rect else {
            return;
        };
        for (edge, field) in self.fields.clone() {
            let value = rect.get(edge).to_string();
            if !field.focus_handle(cx).is_focused(window) && field.read(cx).value() != value {
                field.update(cx, |f, cx| f.set_value(value, window, cx));
            }
        }
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_fields(window, cx);
        cx.notify();
    }

    fn commit_field(&mut self, edge: Edge, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(rect), Some(size)) = (self.session.rect, self.session.size) else {
            return;
        };
        if !self.editable() {
            return;
        }
        let text = self.field(edge).read(cx).value().to_string();
        self.session
            .select(crop::commit_text(rect, edge, &text, size));
        // Restore invalid input and show the clamped position.
        if let Some(rect) = self.session.rect {
            let value = rect.get(edge).to_string();
            self.field(edge)
                .update(cx, |f, cx| f.set_value(value, window, cx));
        }
        self.changed(window, cx);
    }

    /// Up/Down or the spinner on a pixel field: the browser steps the
    /// number input and fires `change`, which commits (`commitPosition`).
    fn step_field(&mut self, edge: Edge, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(size) = self.session.size else {
            return;
        };
        if !self.editable() {
            return;
        }
        let max = if edge.horizontal() {
            size.width
        } else {
            size.height
        };
        let field = self.field(edge).clone();
        field.update(cx, |f, cx| f.focus(window, cx));
        let text = field.read(cx).value().to_string();
        if let Some(text) = crop::step_text(&text, up, max) {
            field.update(cx, |f, cx| f.set_value(text, window, cx));
            self.commit_field(edge, window, cx);
        }
    }

    /// A pixel field (`<input type="number">`): the text box with the
    /// browser's stacked step buttons at its right.
    fn number_box(
        &self,
        edge: Edge,
        field: &Entity<InputState>,
        editable: bool,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let view = cx.entity().downgrade();
        let spin = Spin {
            width: tk.px(SPIN_WIDTH),
            radius: tk.px(2.),
            icon: tk.px(8.),
            fill: tk.c(|t| t.background),
            stroke: tk.c(|t| t.control_stroke.over(t.background)),
            glyph: tk.c(|t| t.text_secondary),
        };
        frame(field, !editable, tk, window, cx)
            .w(tk.px(66.))
            // The spinner is shorter than the 30px inside of the box.
            .py(tk.px((30. - SPIN_HEIGHT) / 2.))
            .child(
                gpui_kit::base::NumberInput::new(field)
                    .controls_right()
                    .disabled(!editable)
                    .accessibility_label(format!("{} pixel position", edge.name()))
                    .size_full()
                    .on_step(move |action, window, cx| {
                        let up = action == gpui_kit::base::StepAction::Increment;
                        view.update(cx, |v, cx| v.step_field(edge, up, window, cx))
                            .ok();
                    })
                    .input(editor(field, !editable, tk))
                    .increment_button(move |b| spin.button(b, true))
                    .decrement_button(move |b| spin.button(b, false)),
            )
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editable() {
            self.session.reset();
            self.changed(window, cx);
        }
    }

    fn zoom_by(&mut self, zoom: f32, cx: &mut Context<Self>) {
        if self.busy() || self.confirm {
            return;
        }
        self.zoom = zoom;
        if zoom <= 1. {
            self.pan = Point::default();
        }
        cx.notify();
    }

    fn start_gesture(
        &mut self,
        grip: Grip,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        if !self.editable() || self.gesture.is_some() {
            return;
        }
        let (Some(rect), Some(size)) = (self.session.rect, self.session.size) else {
            return;
        };
        let Some(image) = self.geometry.get().image else {
            return;
        };
        let Some(origin) = crop::pixel_point(point_f32(e.position), bounds_f32(image), size) else {
            return;
        };
        let target = match grip {
            Grip::Edge(edge) => Target::Edge(edge),
            Grip::Corner(c) => Target::Corner(c),
            Grip::Move => Target::Move,
        };
        self.handles[&target].focus(window, cx);
        self.gesture = Some(Gesture { grip, origin, rect });
        cx.notify();
    }

    fn drag(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(gesture), Some(size)) = (&self.gesture, self.session.size) else {
            return;
        };
        if !self.editable() {
            return;
        }
        let Some(image) = self.geometry.get().image else {
            return;
        };
        let Some((x, y)) = crop::pixel_point(point_f32(position), bounds_f32(image), size) else {
            return;
        };
        let next = match gesture.grip {
            Grip::Move => gesture
                .rect
                .translate(x - gesture.origin.0, y - gesture.origin.1, size),
            Grip::Edge(edge) => {
                let current = self.session.rect.unwrap_or(gesture.rect);
                current.set_edge(edge, if edge.horizontal() { x } else { y }, size)
            }
            Grip::Corner(c) => gesture.rect.set_corner(c, x, y, size),
        };
        if Some(next) != self.session.rect {
            self.session.select(next);
            self.changed(window, cx);
        }
    }

    fn end_gesture(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.gesture.is_some() {
            // The release position commits before an immediate Save.
            self.drag(position, window, cx);
            self.gesture = None;
            cx.notify();
        }
    }

    // ── Keyboard ─────────────────────────────────────────────────────────

    /// The enabled targets, in the WebView's DOM (Tab) order.
    fn order(&self, cx: &App) -> Vec<Target> {
        let mut order = Vec::new();
        if self.session.can_close() {
            order.push(Target::Close);
        }
        if self.editable() {
            order.push(Target::Move);
            order.extend(Edge::ALL.map(Target::Edge));
            order.extend(Corner::ALL.map(Target::Corner));
        }
        let view = !self.busy() && !self.confirm;
        if view && self.zoom > 1. {
            order.push(Target::ZoomOut);
        }
        if view {
            order.push(Target::Fit);
        }
        if view && self.zoom < crop::MAX_VIEW_ZOOM {
            order.push(Target::ZoomIn);
        }
        if self.editable() {
            order.extend(Edge::ALL.map(Target::Field));
            order.push(Target::Reset);
        }
        if self.confirm {
            if !self.busy() {
                order.extend([Target::KeepEditing, Target::Confirm]);
            }
        } else {
            if !self.busy() {
                order.push(Target::CopyName);
            }
            if self.session.can_close() {
                order.push(Target::Cancel);
            }
            if self.session.can_save() && self.capture.is_some() {
                order.push(Target::Replace);
                if !self.copy_name.read(cx).value().trim().is_empty() {
                    order.push(Target::Save);
                }
            }
        }
        order
    }

    fn cycle(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let order = self.order(cx);
        if order.is_empty() {
            return;
        }
        let at = order
            .iter()
            .position(|t| self.target_focus(*t, cx).contains_focused(window, cx));
        let next = match (at, back) {
            (None, false) => 0,
            (None, true) => order.len() - 1,
            (Some(i), false) => (i + 1) % order.len(),
            (Some(i), true) => (i + order.len() - 1) % order.len(),
        };
        self.target_focus(order[next], cx).focus(window, cx);
        // Focus shows what it reaches: the card scrolls its section in.
        self.scroll.scroll_to_item(self.section(order[next]));
        cx.notify();
    }

    /// The card's child (in `render`'s order) that holds `target`.
    fn section(&self, target: Target) -> usize {
        let dimensions = self.session.rect.is_some() && self.session.phase != Phase::Loading;
        let note = dimensions
            && matches!(
                self.capture.as_ref().map(|c| c.format),
                Some("ICNS" | "AVIF")
            );
        match target {
            Target::Close => 0,
            Target::Move
            | Target::Edge(_)
            | Target::Corner(_)
            | Target::ZoomOut
            | Target::Fit
            | Target::ZoomIn => 1,
            Target::Field(_) | Target::Reset => 2,
            _ => {
                2 + usize::from(dimensions)
                    + usize::from(note)
                    + usize::from(self.session.error.is_some())
            }
        }
    }

    fn activate(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Target::Close | Target::Cancel => self.close(cx),
            Target::ZoomOut => self.zoom_by(crop::zoom_out(self.zoom), cx),
            Target::Fit => self.zoom_by(1., cx),
            Target::ZoomIn => self.zoom_by(crop::zoom_in(self.zoom), cx),
            Target::Reset => self.reset(window, cx),
            Target::Replace => {
                if self.session.can_save() && self.capture.is_some() {
                    self.confirm = true;
                    // `data-autofocus` on Keep editing.
                    self.handles[&Target::KeepEditing].focus(window, cx);
                    cx.notify();
                }
            }
            Target::KeepEditing => {
                if !self.busy() {
                    self.confirm = false;
                    self.handles[&Target::Replace].focus(window, cx);
                    cx.notify();
                }
            }
            Target::Confirm => self.save(Destination::Replace, window, cx),
            Target::Save => {
                let name = self.copy_name.read(cx).value().to_string();
                if !name.trim().is_empty() {
                    self.save(Destination::Copy(name), window, cx);
                }
            }
            _ => {}
        }
    }

    /// Escape and the canvas handles' keys; a focused button takes its own
    /// (`ui::keyed`).
    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        let shift = e.keystroke.modifiers.shift;
        let focused = self.focused(window, cx);
        // Escape is the editor's while it is open, even when a save holds
        // it (the save keeps modal ownership, #681).
        if key == "escape" {
            cx.stop_propagation();
            self.close(cx);
            return;
        }
        let (Some(rect), Some(size)) = (self.session.rect, self.session.size) else {
            return;
        };
        let next = match focused {
            Some(Target::Edge(edge)) if self.editable() => {
                crop::key_edge(rect, edge, key, shift, size)
            }
            Some(Target::Corner(c)) if self.editable() => {
                crop::key_selection(rect, Some(c), key, shift, size)
            }
            Some(Target::Move) if self.editable() => {
                crop::key_selection(rect, None, key, shift, size)
            }
            _ => None,
        };
        if let Some(next) = next {
            cx.stop_propagation();
            self.session.select(next);
            self.changed(window, cx);
        }
    }

    // ── Save and close ───────────────────────────────────────────────────

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.session.can_close() {
            cx.emit(DialogEvent::Close);
        }
    }

    fn save(&mut self, destination: Destination, window: &mut Window, cx: &mut Context<Self>) {
        let Some(capture) = self.capture.clone() else {
            return;
        };
        let Some((rect, viewport)) = self.session.begin_save() else {
            return;
        };
        let request = SaveRequest {
            path: capture.path,
            revision: capture.revision,
            rect,
            viewport,
            destination,
        };
        let session = crate::ui::mutations::session(window, cx);
        let mutations = AppState::get(cx).mutations.clone();
        let save = AppState::get(cx)
            .image_crop
            .save(&mutations, session.client, request);
        let save = crate::ui::mutations::tracked(save, cx);
        let client = session.client;
        cx.notify();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let forward = save.await;
            // Publication belongs to the save, not to this editor: it lands
            // even when the editor or its window is gone.
            cx.update(|cx| {
                crate::ui::mutations::publish(forward.affected.clone(), cx);
                AppState::request_prune(cx);
                match (&forward.result, &forward.warning) {
                    (Ok(_), Some(warning)) => {
                        crate::ui::mutations::toast(client, ToastKind::Error, warning.clone(), cx)
                    }
                    (Ok(receipt), None) => crate::ui::mutations::toast(
                        client,
                        ToastKind::Success,
                        format!("Saved {}", wire::display(&receipt.path)),
                        cx,
                    ),
                    (Err(_), _) => {}
                }
            });
            this.update(cx, |this, cx| match forward.result {
                Ok(_) => {
                    this.session.phase = Phase::Editing;
                    cx.emit(DialogEvent::Close);
                }
                Err(error) => {
                    this.session.save_failed(error);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The opening went away: its picture leaves the GPU atlas, and the
    /// opening picture (the source path in the preview's picture cache,
    /// shared with the preview) is evicted, so nothing later serves the
    /// pre-edit pixels for a file a Replace rewrote, and a closed editor
    /// keeps no full-size decode.
    pub fn release(&mut self, window: &mut Window, cx: &mut App) {
        if let Some((_, surface, _)) = self.tool_surface.take() {
            surface.update(cx, |s, cx| s.notify_closed(cx));
        }
        if let Some(picture) = self.picture.take() {
            window.drop_image(picture).ok();
        }
        crate::ui::preview::picture::evict(&self.source, window, cx);
    }
}

fn point_f32(p: Point<Pixels>) -> (f32, f32) {
    (f32::from(p.x), f32::from(p.y))
}

fn bounds_f32(b: Bounds<Pixels>) -> (f32, f32, f32, f32) {
    (
        f32::from(b.origin.x),
        f32::from(b.origin.y),
        f32::from(b.size.width),
        f32::from(b.size.height),
    )
}

// ── Rendering ────────────────────────────────────────────────────────────

impl ImageEditorView {
    /// `.crop-actions .btn`: `modal.css`'s `.btn` in the crop editor's
    /// compact size.
    #[allow(clippy::too_many_arguments)]
    fn button(
        &self,
        target: Target,
        id: &'static str,
        label: &'static str,
        kind: Kind,
        enabled: bool,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.button_base(target, id, label, kind, enabled, tk, window, cx)
            .test_support()
    }

    /// [`Self::button`] before its test bounds are recorded, for callers
    /// that resize it (they record them).
    #[allow(clippy::too_many_arguments)]
    fn button_base(
        &self,
        target: Target,
        id: &'static str,
        label: &'static str,
        kind: Kind,
        enabled: bool,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let handle = &self.handles[&target];
        let focused = enabled && handle.is_focused(window);
        let el = button::sized_frame(
            id,
            Family::Modal,
            kind,
            button::Size::Crop,
            tk.t.background,
            tk,
        )
        .when(!label.is_empty(), |d| d.child(label.test_text(label)));
        let el = if enabled {
            // A press focuses the button, so a pixel field still being typed
            // in commits (on its blur) before the click runs.
            let focus = handle.clone();
            let el = el.on_mouse_down(MouseButton::Left, move |_, w, cx| focus.focus(w, cx));
            let press = keyed::press(cx, move |this, w, cx| this.activate(target, w, cx));
            let stop = keyed::Stop {
                id: id.into(),
                radius: px(0.),
                keys: keyed::Keys::Button,
                click: true,
            };
            let unringed = crate::ui::pane::unringed(tk);
            keyed::control_on(el, Some(handle), stop, press, &unringed, window, cx)
        } else {
            el.track_focus(handle)
        };
        el.when(focused, |d| d.child(button::focus_ring(Family::Modal, tk)))
            .unavailable(!enabled, 0.5)
    }

    fn render_header(&self, tk: &Tokens, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let subtitle = match self.session.size {
            Some(s) => format!("{} \u{b7} {} \u{d7} {}", self.name, s.width, s.height),
            None => format!("{} ", self.name),
        };
        let closable = self.session.can_close();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(tk.px(12.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .id("image-editor-title")
                            .test_support()
                            .text_size(tk.text_px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_primary))
                            .child("Edit image".test_text("Edit image")),
                    )
                    .child(
                        div()
                            .id("image-editor-subtitle")
                            .gtk_tooltip(wire::display(&self.source))
                            .test_support()
                            .mt(tk.px(4.))
                            .text_size(tk.text_px(11.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(subtitle.clone().test_text(subtitle)),
                    ),
            )
            // `.crop-close`: 28px square, no padding.
            .child(
                self.button_base(
                    Target::Close,
                    "crop-close",
                    "",
                    Kind::Secondary,
                    closable,
                    tk,
                    window,
                    cx,
                )
                .size(tk.px(28.))
                .px_0()
                .py_0()
                .child(Icon::new(IconName::X).with_size(tk.px(16.)))
                .gtk_tooltip("Close")
                .test_support(),
            )
    }

    /// The stage while loading: the provisional picture of the file itself
    /// and the status pill.
    fn render_loading(&self, stage_height: f32, tk: &Tokens) -> AnyElement {
        // Decoded within the preview's budget (#208), and shared with it.
        let picture = crate::ui::preview::picture::source(&self.source);
        div()
            .id("crop-loading")
            .test_support()
            .relative()
            .flex_none()
            .h(tk.px(stage_height))
            .p(tk.px(24.))
            .border_1()
            .border_color(tk.c(|t| t.control_stroke.over(t.background)))
            .rounded(tk.radius(RADIUS_SM))
            .bg(stage_fill(tk))
            .child(
                img(picture)
                    .id("crop-provisional")
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .test_support(),
            )
            .child(
                div()
                    .absolute()
                    .bottom(tk.px(12.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("crop-loading-status")
                            .test_support()
                            .px(tk.px(8.))
                            .py(tk.px(4.))
                            .border_1()
                            .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                            .rounded(tk.radius(RADIUS_SM))
                            .bg(tk.c(|t| t.background))
                            .text_size(tk.text_px(11.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .whitespace_nowrap()
                            .child(
                                "Loading original image\u{2026}"
                                    .test_text("Loading original image\u{2026}"),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// The selection over the image, in fractions of it: shade, outline,
    /// grid and handles.
    fn render_selection(
        &self,
        rect: CropRect,
        size: PixelSize,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let fx = |v: u32| v as f32 / size.width as f32;
        let fy = |v: u32| v as f32 / size.height as f32;
        let (l, t, r, b) = (fx(rect.left), fy(rect.top), fx(rect.right), fy(rect.bottom));
        let shade = || div().absolute().bg(black().opacity(0.55));
        let editable = self.editable();
        let dragging = self.gesture.is_some();
        let focus_within = [Target::Move]
            .into_iter()
            .chain(Edge::ALL.map(Target::Edge))
            .chain(Corner::ALL.map(Target::Corner))
            .any(|t| self.handles[&t].is_focused(window));
        let grid = self.hover || dragging || focus_within;
        let handle_focus = |t: Target| editable && self.handles[&t].is_focused(window);
        let half = tk.px(HANDLE / 2.);
        let mut out: Vec<AnyElement> = vec![
            shade()
                .left_0()
                .right_0()
                .top_0()
                .h(relative(t))
                .into_any_element(),
            shade()
                .left_0()
                .right_0()
                .top(relative(b))
                .bottom_0()
                .into_any_element(),
            shade()
                .left_0()
                .w(relative(l))
                .top(relative(t))
                .h(relative(b - t))
                .into_any_element(),
            shade()
                .left(relative(r))
                .right_0()
                .top(relative(t))
                .h(relative(b - t))
                .into_any_element(),
        ];
        let line = || div().absolute().bg(white().opacity(0.35));
        let mut selection = div()
            .id("crop-selection")
            .test_support()
            .absolute()
            .left(relative(l))
            .top(relative(t))
            .w(relative(r - l))
            .h(relative(b - t))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.hover = *hovered;
                cx.notify();
            }))
            // `outline: 1px solid white`, outside the box.
            .child(
                div()
                    .absolute()
                    .top(px(-1.))
                    .left(px(-1.))
                    .right(px(-1.))
                    .bottom(px(-1.))
                    .border_1()
                    .border_color(white()),
            )
            .child(
                div()
                    .id("crop-move")
                    .gtk_tooltip("Drag to move the selection; arrow keys to nudge")
                    .test_support()
                    .track_focus(&self.handles[&Target::Move])
                    .absolute()
                    .size_full()
                    .when(handle_focus(Target::Move), |d| focus_outline(d, tk))
                    // `.crop-move { cursor: move }`: GPUI's `cursor_move` is
                    // the grabbing hand.
                    .when(editable, |d| {
                        d.cursor(CursorStyle::Move).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, w, cx| {
                                this.start_gesture(Grip::Move, e, w, cx)
                            }),
                        )
                    }),
            );
        if grid {
            for f in [1. / 3., 2. / 3.] {
                selection = selection
                    .child(line().top_0().bottom_0().w(px(1.)).left(relative(f)))
                    .child(line().left_0().right_0().h(px(1.)).top(relative(f)));
            }
        }
        for edge in Edge::ALL {
            let target = Target::Edge(edge);
            let (bar_w, bar_h) = if edge.horizontal() {
                (4., 16.)
            } else {
                (16., 4.)
            };
            let mut hit = div()
                .id(SharedString::from(format!("crop-edge-{}", edge.name())))
                .test_support()
                .track_focus(&self.handles[&target])
                .absolute()
                .size(tk.px(HANDLE))
                .flex()
                .items_center()
                .justify_center()
                .when(handle_focus(target), |d| focus_outline(d, tk))
                .child(
                    div()
                        .w(tk.px(bar_w))
                        .h(tk.px(bar_h))
                        .rounded(tk.radius(2.))
                        .bg(white())
                        .shadow(vec![handle_shadow(tk)]),
                );
            hit = match edge {
                Edge::Left => hit.left(-half).top(relative(0.5)).mt(-half),
                Edge::Right => hit.right(-half).top(relative(0.5)).mt(-half),
                Edge::Top => hit.top(-half).left(relative(0.5)).ml(-half),
                Edge::Bottom => hit.bottom(-half).left(relative(0.5)).ml(-half),
            };
            if editable {
                hit = if edge.horizontal() {
                    hit.cursor_ew_resize()
                } else {
                    hit.cursor_ns_resize()
                }
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                        this.start_gesture(Grip::Edge(edge), e, w, cx)
                    }),
                );
            }
            selection = selection.child(hit);
        }
        for corner in Corner::ALL {
            let target = Target::Corner(corner);
            let (h, v) = corner.edges();
            let arm = tk.px(12.);
            let thick = tk.px(3.);
            let inset = tk.px(12.);
            let mut mark = div().absolute().w(arm).h(arm).border_color(white());
            mark = match h {
                Edge::Left => mark.left(inset).border_l(thick),
                _ => mark.right(inset).border_r(thick),
            };
            mark = match v {
                Edge::Top => mark.top(inset).border_t(thick),
                _ => mark.bottom(inset).border_b(thick),
            };
            let mut hit = div()
                .id(SharedString::from(format!(
                    "crop-corner-{}",
                    corner.title().to_lowercase().replace(' ', "-")
                )))
                .gtk_tooltip(format!("{} crop corner", corner.title()))
                .test_support()
                .track_focus(&self.handles[&target])
                .absolute()
                .size(tk.px(HANDLE))
                .when(handle_focus(target), |d| focus_outline(d, tk))
                .child(mark);
            hit = match h {
                Edge::Left => hit.left(-half),
                _ => hit.right(-half),
            };
            hit = match v {
                Edge::Top => hit.top(-half),
                _ => hit.bottom(-half),
            };
            if editable {
                hit = hit.cursor(corner_cursor(corner)).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                        this.start_gesture(Grip::Corner(corner), e, w, cx)
                    }),
                );
            }
            selection = selection.child(hit);
        }
        out.push(selection.into_any_element());
        out
    }

    fn render_canvas(
        &self,
        stage_height: f32,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(picture), Some(size)) = (self.picture.clone(), self.session.size) else {
            // A failed capture has no picture URL, so the WebView draws no
            // stage (`{:else if editorState.url}`); only the error shows.
            return div().into_any_element();
        };
        let overlay = match self.session.rect {
            Some(rect) => self.render_selection(rect, size, tk, window, cx),
            None => Vec::new(),
        };
        let checker = (
            tk.c(|t| t.control_stroke.over(t.background)),
            tk.c(|t| t.background),
            tk.px(8.),
        );
        let image = div()
            .id("crop-image")
            .test_support()
            .relative()
            .size_full()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| paint_checker(bounds, checker, window),
                )
                .absolute()
                .size_full(),
            )
            .child(
                img(ImageSource::Render(picture))
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            )
            .children(overlay)
            .into_any_element();
        let zoom = self.zoom;
        let pan = self.pan;
        let geometry = self.geometry.clone();
        let design = tk.scale;
        let fitted = fit_to_bounds(move |area, _, _| {
            // Fit in the card's CSS pixels (the app zoom applies after).
            let css = crop::fit_scale(
                size,
                (
                    f32::from(area.size.width) / design,
                    f32::from(area.size.height) / design,
                ),
                zoom,
            );
            let w = size.width as f32 * css * design;
            let h = size.height as f32 * css * design;
            let pad = crop::STAGE_PADDING * design;
            let content = size_f(w + pad * 2., h + pad * 2.);
            let overflow = gpui_kit::size(
                (content.width - area.size.width).max(px(0.)),
                (content.height - area.size.height).max(px(0.)),
            );
            let pan = point(
                pan.x.clamp(px(0.), overflow.width),
                pan.y.clamp(px(0.), overflow.height),
            );
            let x = if overflow.width > px(0.) {
                area.origin.x - pan.x + px(pad)
            } else {
                area.origin.x + (area.size.width - px(w)) / 2.
            };
            let y = if overflow.height > px(0.) {
                area.origin.y - pan.y + px(pad)
            } else {
                area.origin.y + (area.size.height - px(h)) / 2.
            };
            let origin = point(x, y);
            geometry.set(Geometry {
                image: Some(Bounds {
                    origin,
                    size: size_f(w, h),
                }),
                overflow,
            });
            (
                origin,
                div().w(px(w)).h(px(h)).child(image).into_any_element(),
            )
        })
        .size_full();
        div()
            .id("crop-stage")
            .test_support()
            .flex_none()
            .h(tk.px(stage_height))
            .border_1()
            .border_color(tk.c(|t| t.control_stroke.over(t.background)))
            .rounded(tk.radius(RADIUS_SM))
            .bg(stage_fill(tk))
            .overflow_hidden()
            .on_scroll(cx.listener(|this, e: &ScrollEvent, w, cx| {
                let overflow = this.geometry.get().overflow;
                if overflow.width <= px(0.) && overflow.height <= px(0.) {
                    return;
                }
                let delta = e.delta.pixel_delta(w.line_height());
                let pan = point(
                    (this.pan.x - delta.x).clamp(px(0.), overflow.width),
                    (this.pan.y - delta.y).clamp(px(0.), overflow.height),
                );
                // A scroller at its limit hands the wheel on to the card,
                // as the browser chains scrolling.
                if pan == this.pan {
                    return;
                }
                this.pan = pan;
                cx.stop_propagation();
                cx.notify();
            }))
            .child(fitted)
            .into_any_element()
    }

    fn render_view_controls(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let view = !self.busy() && !self.confirm;
        let square = |this: &Self,
                      target: Target,
                      id: &'static str,
                      title: &'static str,
                      icon: IconName,
                      enabled: bool,
                      window: &mut Window,
                      cx: &mut Context<Self>| {
            this.button_base(target, id, "", Kind::Secondary, enabled, tk, window, cx)
                .w(tk.px(28.))
                .h(tk.px(28.))
                .px_0()
                .child(Icon::new(icon).with_size(tk.px(16.)))
                .gtk_tooltip(title)
                .test_support()
        };
        div()
            .flex()
            .items_center()
            .gap(tk.px(8.))
            .pt(tk.px(8.))
            .text_size(tk.text_px(11.))
            .when(self.session.rect.is_some(), |d| {
                let hint = "Drag edges or corners to crop. Drag inside to move.";
                d.child(
                    div()
                        .id("crop-hint")
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .text_color(tk.c(|t| t.text_secondary))
                        .child(hint.test_text(hint)),
                )
            })
            .child(
                div()
                    .id("crop-zoom")
                    .test_support()
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .gap(tk.px(4.))
                    .child(square(
                        self,
                        Target::ZoomOut,
                        "crop-zoom-out",
                        "Zoom out",
                        IconName::Minus,
                        view && self.zoom > 1.,
                        window,
                        cx,
                    ))
                    .child(
                        self.button_base(
                            Target::Fit,
                            "crop-fit",
                            "Fit",
                            Kind::Secondary,
                            view,
                            tk,
                            window,
                            cx,
                        )
                        .h(tk.px(28.))
                        .px(tk.px(8.))
                        .test_support(),
                    )
                    .child(square(
                        self,
                        Target::ZoomIn,
                        "crop-zoom-in",
                        "Zoom in",
                        IconName::Plus,
                        view && self.zoom < crop::MAX_VIEW_ZOOM,
                        window,
                        cx,
                    )),
            )
    }

    fn render_dimensions(
        &self,
        rect: CropRect,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let editable = self.editable();
        let output = rect.output();
        let selected = format!("Selected: {} \u{d7} {} px", output.width, output.height);
        // `@media (max-width: 700px)`: `.crop-output { margin-left: 0 }`.
        let narrow = f32::from(window.viewport_size().width) <= 700.;
        div()
            .id("crop-dimensions")
            .test_support()
            .flex()
            .flex_wrap()
            .items_end()
            .gap(tk.px(8.))
            .children(self.fields.iter().map(|(edge, field)| {
                div()
                    .id(SharedString::from(format!("crop-field-{}", edge.name())))
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap(tk.px(4.))
                    .text_size(tk.text_px(11.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(edge.title().test_text(edge.title()))
                    .child(self.number_box(*edge, field, editable, tk, window, cx))
            }))
            .child(
                div()
                    .id("crop-output")
                    .test_support()
                    .when(!narrow, |d| d.ml_auto())
                    .my_auto()
                    .text_size(tk.text_px(11.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .whitespace_nowrap()
                    .child(selected.clone().test_text(selected)),
            )
            // `.crop-reset`: 4px 8px padding.
            .child(
                self.button_base(
                    Target::Reset,
                    "crop-reset",
                    "Reset",
                    Kind::Secondary,
                    editable,
                    tk,
                    window,
                    cx,
                )
                .px(tk.px(8.))
                .gtk_tooltip("Restore the full image")
                .test_support(),
            )
    }

    fn render_footer(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let can_save = self.session.can_save() && self.capture.is_some() && !self.confirm;
        let busy = self.busy();
        let name = self.copy_name.read(cx).value().to_string();
        if self.confirm {
            let line = format!(
                "Replace {} with this crop? This changes the original image.",
                self.name
            );
            return div()
                .id("crop-confirm-group")
                .test_support()
                .border_1()
                .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                .rounded(tk.radius(RADIUS_SM))
                .p(tk.px(12.))
                .child(
                    div()
                        .mb(tk.px(12.))
                        .text_size(tk.text_px(11.))
                        .text_color(tk.c(|t| t.text_primary))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .child("Replace\u{a0}")
                                .child(div().font_weight(FontWeight::BOLD).child(self.name.clone()))
                                .child("\u{a0}with this crop? This changes the original image.")
                                .test_text(line),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .flex_wrap()
                        .gap(tk.px(8.))
                        .child(self.button(
                            Target::KeepEditing,
                            "crop-keep-editing",
                            "Keep editing",
                            Kind::Secondary,
                            !busy,
                            tk,
                            window,
                            cx,
                        ))
                        .child(self.button(
                            Target::Confirm,
                            "crop-confirm",
                            "Confirm replacement",
                            Kind::Danger,
                            !busy,
                            tk,
                            window,
                            cx,
                        )),
                )
                .into_any_element();
        }
        // `@media (max-width: 700px)`: the name takes its own line and the
        // actions wrap under it, right-aligned.
        let narrow = f32::from(window.viewport_size().width) <= 700.;
        div()
            .id("crop-footer")
            .test_support()
            .flex()
            .items_end()
            .when(narrow, |d| d.flex_wrap())
            .gap(tk.px(if narrow { 12. } else { 16. }))
            .pt(tk.px(12.))
            .border_t_1()
            .border_color(tk.c(|t| t.divider.over(t.background)))
            .child(
                div()
                    .id("crop-copy-name")
                    .test_support()
                    .flex_1()
                    .min_w(tk.px(120.))
                    .when(narrow, |d| d.flex_basis(relative(1.)))
                    .flex()
                    .flex_col()
                    .gap(tk.px(4.))
                    .text_size(tk.text_px(11.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child("Copy filename".test_text("Copy filename"))
                    .child(text_box(&self.copy_name, busy, tk, window, cx)),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .flex_wrap()
                    .when(narrow, |d| d.ml_auto())
                    .gap(tk.px(8.))
                    .child(self.button(
                        Target::Cancel,
                        "crop-cancel",
                        "Cancel",
                        Kind::Secondary,
                        self.session.can_close(),
                        tk,
                        window,
                        cx,
                    ))
                    .child(self.button(
                        Target::Replace,
                        "crop-replace",
                        "Replace original\u{2026}",
                        Kind::Secondary,
                        can_save,
                        tk,
                        window,
                        cx,
                    ))
                    .child(self.button(
                        Target::Save,
                        "crop-save",
                        "Save copy",
                        Kind::Primary,
                        can_save && !name.trim().is_empty(),
                        tk,
                        window,
                        cx,
                    )),
            )
            .into_any_element()
    }
}

impl Render for ImageEditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let viewport = window.viewport_size();
        let design_w = f32::from(viewport.width) / tk.scale;
        let design_h = f32::from(viewport.height) / tk.scale;
        let card_w = CARD_WIDTH.min(design_w - 32.).max(0.);
        // `min(50vh, 460px)`, or the short-window rule under 600px.
        let stage_height = if design_h * tk.scale <= 600. {
            STAGE_MIN.max(design_h - 280.)
        } else {
            (design_h * 0.5).clamp(STAGE_MIN, STAGE_HEIGHT)
        };
        let gutter = tk.px(tk.scrollbar().gutter);
        let stage = if self.session.phase == Phase::Loading {
            self.render_loading(stage_height, &tk)
        } else {
            self.render_canvas(stage_height, &tk, window, cx)
        };
        let mut body = div()
            .id("crop-editor-image")
            .flex()
            .flex_col()
            .min_w_0()
            .child(stage);
        if self.session.phase != Phase::Loading && self.picture.is_some() {
            body = body.child(self.render_view_controls(&tk, window, cx));
        }
        let format = self.capture.as_ref().map(|c| c.format);
        let note = |text: String| {
            div()
                .id("crop-note")
                .test_support()
                .text_size(tk.text_px(11.))
                .text_color(tk.c(|t| t.text_secondary))
                .child(text.clone().test_text(text))
        };
        // `@media (max-width: 480px)`: 12px padding.
        let pad = tk.px(if f32::from(viewport.width) <= 480. {
            12.
        } else {
            16.
        });
        let format_str = self.source_format();
        let tools = crate::ui::plugins::image_editor_tools(format_str, cx);
        let tool_tabs = (!tools.is_empty()).then(|| {
            let crop_active = self.active_tool.is_none();
            let active_bg = tk.c(|t| t.selection().over(t.background));
            let stroke = tk.c(|t| t.control_stroke.over(t.background));
            div()
                .id("image-editor-tools")
                .test_support()
                .mt(tk.px(10.))
                .pb(tk.px(8.))
                .border_b_1()
                .border_color(tk.c(|t| t.divider.over(t.background)))
                .flex()
                .items_center()
                .gap(tk.px(6.))
                .child(
                    div()
                        .id("image-editor-tool-crop")
                        .test_support()
                        .px(tk.px(10.))
                        .py(tk.px(5.))
                        .rounded(tk.radius(RADIUS_SM))
                        .cursor_pointer()
                        .text_size(tk.text_px(12.))
                        .font_weight(if crop_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(tk.c(|t| {
                            if crop_active {
                                t.text_primary
                            } else {
                                t.text_secondary
                            }
                        }))
                        .when(crop_active, |d| {
                            d.bg(active_bg).border_1().border_color(stroke)
                        })
                        .on_click(cx.listener(|this, _, w, cx| this.select_tool(None, w, cx)))
                        .child("Crop".test_text("Crop")),
                )
                .children(tools.into_iter().map(|(_, _, decl)| {
                    let is_active = self.active_tool.as_deref() == Some(decl.id.as_str());
                    let tid = decl.id.clone();
                    let label = decl.title.clone();
                    div()
                        .id(SharedString::from(format!("image-editor-tool-{}", decl.id)))
                        .test_support()
                        .px(tk.px(10.))
                        .py(tk.px(5.))
                        .rounded(tk.radius(RADIUS_SM))
                        .cursor_pointer()
                        .text_size(tk.text_px(12.))
                        .font_weight(if is_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(tk.c(|t| {
                            if is_active {
                                t.text_primary
                            } else {
                                t.text_secondary
                            }
                        }))
                        .when(is_active, |d| {
                            d.bg(active_bg).border_1().border_color(stroke)
                        })
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.select_tool(Some(tid.clone()), w, cx);
                        }))
                        .child(label.clone().test_text(label))
                }))
        });

        let mut card = div()
            .id("image-editor-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .p(pad)
            .pr(pad + gutter)
            .child(self.render_header(&tk, window, cx))
            .children(tool_tabs);

        if let Some((_, surface, _)) = &self.tool_surface {
            card = card.child(
                div()
                    .mt(tk.px(12.))
                    .h(tk.px(520.))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(surface.clone()),
            );
        } else {
            // `.crop-editor`'s 12px gap separates the header, the image
            // column, the error and the footer. The column (`.editor-image`)
            // stacks the canvas, its controls, the pixel fields and the
            // format note with none; they stay separate children so focus can
            // scroll each into view.
            card = card.child(body.mt(tk.px(12.)));
            if let (Some(rect), false) = (self.session.rect, self.session.phase == Phase::Loading) {
                card = card.child(self.render_dimensions(rect, &tk, window, cx));
                if let Some(size) = self.session.size {
                    match format {
                        Some("ICNS") => {
                            card = card.child(note(format!(
                                "ICNS retains each original icon size. The selected region is centered with transparent padding; largest output canvas: {} \u{d7} {} px.",
                                size.width, size.height
                            )))
                        }
                        Some("AVIF") => {
                            card = card.child(note(
                                "First-frame crop preview. Saving retains AVIF format, all frames, timing, color and HDR metadata.".into(),
                            ))
                        }
                        _ => {}
                    }
                }
            }
            if let Some(error) = &self.session.error {
                // `.modal-card .error-message`'s `modal-shake` (AUD-7).
                card = card.child(crate::ui::motion::shake(
                    div()
                        .id("crop-error")
                        .mt(tk.px(12.))
                        .test_support()
                        .text_size(tk.text_px(11.))
                        .text_color(tk.c(|t| t.critical))
                        .child(error.clone().test_text(error.clone())),
                    "crop-error-shake",
                    tk.px(1.),
                ));
            }
            card = card.child(
                div()
                    .mt(tk.px(12.))
                    .child(self.render_footer(&tk, window, cx)),
            );
            if self.session.phase == Phase::Saving {
                card = card.child(note("Saving crop\u{2026}".into()).mt(tk.px(12.)));
            }
        }
        // `closeOnBackdrop={false}`: the dimmed layer takes the pointer but
        // never closes; it follows a held drag anywhere in the window.
        div()
            .id("image-editor-backdrop")
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .bg(crate::ui::theme::modal_backdrop(tk.t.dark))
            .occlude()
            .child(crate::ui::modal::backdrop_blur(&tk))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                if this.gesture.is_some() {
                    if e.pressed_button == Some(MouseButton::Left) {
                        this.drag(e.position, w, cx);
                    } else {
                        this.end_gesture(e.position, w, cx);
                    }
                }
            }))
            .capture_any_mouse_up(cx.listener(|this, e: &MouseUpEvent, w, cx| {
                if e.button == MouseButton::Left {
                    this.end_gesture(e.position, w, cx);
                }
            }))
            .child(
                div()
                    .id("image-editor")
                    .test_support()
                    .key_context(CONTEXT)
                    .track_focus(&self.focus)
                    .capture_key_down(cx.listener(Self::key_down))
                    .on_action(cx.listener(|this, _: &FocusNext, w, cx| this.cycle(false, w, cx)))
                    .on_action(cx.listener(|this, _: &FocusPrev, w, cx| this.cycle(true, w, cx)))
                    // Modal: no window command runs while the editor is open.
                    .capture_action(|_: &Run, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .relative()
                    .w(tk.px(card_w))
                    .max_h(px(f32::from(viewport.height) - f32::from(tk.px(32.))))
                    .flex()
                    .flex_col()
                    .rounded(tk.radius(RADIUS_LG))
                    .bg(tk.c(|t| t.background))
                    .border_1()
                    .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
                    .shadow(vec![BoxShadow {
                        color: black().opacity(if tk.t.dark { 0.6 } else { 0.18 }),
                        offset: point(px(0.), tk.px(32.)),
                        blur_radius: tk.px(64.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(card)
                    .child(crate::ui::scrollbar::vertical(
                        "image-editor-vbar",
                        &self.scroll,
                        &tk,
                    )),
            )
    }
}

fn size_f(w: f32, h: f32) -> Size<Pixels> {
    size(px(w), px(h))
}

/// `color-mix(in srgb, var(--background-solid), #000 8%)`.
fn stage_fill(tk: &Tokens) -> Hsla {
    let b = tk.t.background;
    let mix = |c: u8| (f32::from(c) * 0.92).round() as u8;
    hsla(crate::domain::theme::Rgba(
        mix(b.0),
        mix(b.1),
        mix(b.2),
        255,
    ))
}

/// `:focus-visible { outline: 2px solid var(--focus-stroke-outer) }`.
/// Chromium's inner spin button: 15px wide, 17px tall.
const SPIN_WIDTH: f32 = 15.;
const SPIN_HEIGHT: f32 = 17.;

/// The step buttons' colours and sizes, copied into the button closures.
#[derive(Clone, Copy)]
struct Spin {
    width: Pixels,
    radius: Pixels,
    icon: Pixels,
    fill: Hsla,
    stroke: Hsla,
    glyph: Hsla,
}

impl Spin {
    fn button(self, b: gpui_kit::base::Button, up: bool) -> gpui_kit::base::Button {
        let b = b
            .w(self.width)
            .bg(self.fill)
            .border_color(self.stroke)
            .border_l_1()
            .border_r_1()
            .text_color(self.glyph)
            .child(
                Icon::new(if up {
                    IconName::ChevronUp
                } else {
                    IconName::ChevronDown
                })
                .size(self.icon),
            );
        if up {
            b.border_t_1().rounded_t(self.radius)
        } else {
            b.border_b_1().rounded_b(self.radius)
        }
    }
}

/// `.crop-corner.left.top, .crop-corner.right.bottom { cursor:
/// nwse-resize }`, the other two `nesw-resize`. (GPUI's doc comments on
/// these two variants are swapped; every platform maps
/// `ResizeUpLeftDownRight` to the NW-SE arrow.)
fn corner_cursor(corner: Corner) -> CursorStyle {
    match corner {
        Corner::TopLeft | Corner::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        Corner::TopRight | Corner::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

/// `.crop-editor input`: 32px tall, 4px/8px padding, the control fill and
/// stroke, the small radius; the focus ring while its editor has focus.
fn frame(
    input: &Entity<InputState>,
    disabled: bool,
    tk: &Tokens,
    window: &Window,
    cx: &App,
) -> Div {
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    let d = div()
        // An `<input>`'s I-beam over its padding too (AUD-6).
        .when(!disabled, |d| d.cursor_text())
        .flex()
        .items_center()
        .h(tk.px(32.))
        .px(tk.px(8.))
        .rounded(tk.radius(RADIUS_SM))
        .border_1()
        .border_color(tk.c(|t| t.control_stroke.over(t.background)))
        .bg(tk.c(|t| t.control_fill.over(t.background)));
    if focused {
        focus_outline(d, tk)
    } else {
        d
    }
}

/// The editor inside a [`frame`], in the label's caption font
/// (`font: inherit`) and the primary text colour.
fn editor(input: &Entity<InputState>, disabled: bool, tk: &Tokens) -> Input {
    Input::new(input)
        .appearance(false)
        .px(px(0.))
        .py(px(0.))
        .text_size(tk.text_px(11.))
        .text_color(tk.c(|t| t.text_primary))
        .disabled(disabled)
}

/// A text field (`.crop-editor input`).
fn text_box(
    input: &Entity<InputState>,
    disabled: bool,
    tk: &Tokens,
    window: &Window,
    cx: &App,
) -> Div {
    frame(input, disabled, tk, window, cx).child(editor(input, disabled, tk))
}

fn focus_outline<E: Styled>(d: E, tk: &Tokens) -> E {
    d.border_2().border_color(tk.c(|t| t.focus_stroke))
}

/// `filter: drop-shadow(0 1px 1px rgb(0 0 0 / 65%))`.
fn handle_shadow(tk: &Tokens) -> BoxShadow {
    BoxShadow {
        color: black().opacity(0.65),
        offset: point(px(0.), tk.px(1.)),
        blur_radius: tk.px(1.),
        spread_radius: px(0.),
        inset: false,
    }
}

/// The transparency checkerboard (`repeating-conic-gradient` 16px tiles:
/// the control stroke in the top-right and bottom-left 8px squares), drawn
/// only where the stage shows it.
fn paint_checker(
    bounds: Bounds<Pixels>,
    (dark, light, cell): (Hsla, Hsla, Pixels),
    window: &mut Window,
) {
    window.paint_quad(fill(bounds, light));
    let visible = bounds.intersect(&window.content_mask().bounds);
    if visible.size.width <= px(0.) || visible.size.height <= px(0.) || cell <= px(0.) {
        return;
    }
    let c = f32::from(cell);
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y);
    let first_col = ((f32::from(visible.origin.x) - ox) / c).floor() as i64;
    let last_col = ((f32::from(visible.right()) - ox) / c).ceil() as i64;
    let first_row = ((f32::from(visible.origin.y) - oy) / c).floor() as i64;
    let last_row = ((f32::from(visible.bottom()) - oy) / c).ceil() as i64;
    for row in first_row.max(0)..last_row {
        for col in first_col.max(0)..last_col {
            // Top-right (odd column, even row) and bottom-left squares.
            if (col + row) % 2 == 1 {
                let square = Bounds {
                    origin: point(px(ox + col as f32 * c), px(oy + row as f32 * c)),
                    size: size(cell, cell),
                }
                .intersect(&bounds);
                window.paint_quad(fill(square, dark));
            }
        }
    }
}

#[cfg(test)]
mod cursor_tests {
    use super::corner_cursor;
    use crate::domain::image_crop::Corner;
    use gpui_kit::CursorStyle;

    /// AUD-6 (`ImageCropCanvas.svelte:203-204`): each corner handle shows
    /// the diagonal it drags along.
    #[test]
    fn crop_corners_show_their_diagonal_resize_cursor() {
        let nwse = CursorStyle::ResizeUpLeftDownRight;
        let nesw = CursorStyle::ResizeUpRightDownLeft;
        assert_eq!(corner_cursor(Corner::TopLeft), nwse);
        assert_eq!(corner_cursor(Corner::BottomRight), nwse);
        assert_eq!(corner_cursor(Corner::TopRight), nesw);
        assert_eq!(corner_cursor(Corner::BottomLeft), nesw);
    }
}
