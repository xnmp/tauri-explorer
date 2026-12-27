//! The preview pane (`components/PreviewPane.svelte`): shows the active
//! pane's single selected file. Content loads on the background executor
//! through [`PreviewState`]'s tickets, so a slow load for an earlier
//! selection never replaces the current one. The workspace places the view
//! in its dock slot, or over the whole window while fullscreen.

use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt as _;
use gpui_kit::base::HandleEdge;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{resize_handle, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::contributions::InfoSection;
use crate::domain::dock_resize::{self, Commit, DockKey, DockResize, Source};
use crate::domain::file_types;
use crate::domain::format::compact_relative_time;
use crate::domain::frontmatter::{self, Property};
use crate::domain::image_zoom::{self, ZoomView};
use crate::domain::preview::{
    self, fullscreen_key, info_rows, visible_children, CsvPreview, DockPosition, FullscreenKey,
    InfoRow, PreviewKind,
};
use crate::domain::preview_image_cache::{self, CachedImage, PreviewImageCache, Variant};
use crate::domain::settings::Settings;
use crate::domain::tab_reorder::DRAG_THRESHOLD;
use crate::domain::video_player::KeyTarget;
use crate::domain::wire;
use crate::model::preview::{
    self as model, PreviewContent, PreviewLoad, PreviewState, PreviewSubject,
};
use crate::model::LockExt;
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::icons::entry_icon;
use crate::ui::keyed;
use crate::ui::markdown;
use crate::ui::modal;
use crate::ui::pane_grip::PaneGrip;
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;
use crate::ui::watch_slot::{self, Landing, WatchSlot};
use gpui_kit::base::{GlobalState, TextSelection};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

mod chrome;
mod diff;
pub(crate) mod fit;
pub mod html;
pub mod math;
pub mod pdf;
pub mod picture;
pub mod video;

/// The zoom as a scale factor, never zero.
fn tk_scale(scale: f32) -> f32 {
    scale.max(0.01)
}

/// `.preview-text { line-height: 1.6 }`.
const TEXT_LINE_HEIGHT: f32 = 1.6;

/// Key context while the fullscreen preview has focus.
pub const PREVIEW_FULLSCREEN: &str = "PreviewFullscreen";

/// The docked pane's hover group.
const FRAME_GROUP: &str = "preview-frame";

/// Folder-preview row height (`PreviewFolderList` ROW_HEIGHT).
const FOLDER_ROW: f32 = 24.0;

/// `--preview-info-inset`: the horizontal inset of the Preview chrome, its
/// info rows and the plugins' Preview-info sections, so they line up
/// (`PreviewPane.svelte`). 16px docked right, 12px in a top or bottom dock.
fn info_inset(vertical: bool) -> f32 {
    if vertical {
        12.
    } else {
        16.
    }
}

/// `.preview-sections` docked right: `flex: 0 1 min(40%, 24rem)`, a size
/// from the pane alone, so the picture keeps its box whatever the sections
/// hold.
const SECTIONS_SHARE: f32 = 0.4;
const SECTIONS_MAX: f32 = 384.;

/// A top or bottom dock's content floor beside plugin sections
/// (`minmax(min(96px, 40%), 1fr)`): the sections yield first.
const CONTENT_FLOOR: f32 = 96.;

#[derive(Debug, Clone, PartialEq)]
pub enum PreviewEvent {
    /// Fullscreen Left/Right: select the previous/next file in the pane.
    StepSibling(i32),
    /// Fullscreen ended; focus returns to the file list.
    ExitedFullscreen,
    /// A button of the working-tree diff (`PreviewDiffView.svelte`).
    Diff(crate::model::git::DiffTarget, DiffRequest),
    /// A file listed in a plugin's section: show it in its folder.
    ShowFile(String),
    /// An action button inside a dynamic SDK v4 plugin PreviewInfo section.
    RunPluginAction {
        package_id: String,
        action: explorer_platform::installed_plugins::ui_protocol::CommandAction,
    },
}

/// What a diff button asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum DiffRequest {
    OpenFile,
    Close,
    /// Stage, unstage or discard the file, or one hunk (`patch`).
    Op(crate::domain::git::DiffOp, Option<String>),
}

/// `overlay`, over the whole window, as the dimmed ground of a large card
/// that holds the fullscreen `preview` (#2435). A press beside it closes it.
pub(super) fn large_card<E>(overlay: E, preview: Entity<PreviewView>, tk: &Tokens) -> AnyElement
where
    E: StatefulInteractiveElement + ParentElement + Styled + IntoElement,
{
    let chrome = modal::Card::ScmConfirm.chrome(tk);
    let shown = preview.clone();
    let card = modal::paint(div(), modal::Card::ScmConfirm, tk)
        .id("preview-card")
        .test_support()
        .size_full()
        .bg(solid_background(tk))
        // The content is square: it stands inside the card's round corners.
        .p(tk.radius(chrome.radius))
        .occlude()
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(shown);
    overlay
        .bg(crate::ui::theme::modal_backdrop(tk.t.dark))
        .child(modal::backdrop_blur(tk))
        .px(relative(0.06))
        .py(relative(0.04))
        .child(card)
        .on_click(move |e, window, cx| {
            if !e.is_keyboard() {
                preview.update(cx, |p, cx| p.set_fullscreen(false, window, cx));
            }
        })
        .into_any_element()
}

/// `--background-solid`: opaque in a translucent window too (#391).
fn solid_background(tk: &Tokens) -> Hsla {
    let crate::domain::theme::Rgba(r, g, b, _) = tk.t.background;
    crate::ui::theme::hsla(crate::domain::theme::Rgba(r, g, b, 255))
}

/// The concrete dock edge for the stored mode and the window's shape.
pub fn dock_position(settings: &Settings, window: &Window) -> DockPosition {
    let vp = window.viewport_size();
    settings
        .dock_mode()
        .resolve(f32::from(vp.width), f32::from(vp.height))
}

/// Drag payload of the dock's resize edge.
#[derive(Clone)]
pub struct PreviewResize;

struct EmptyDrag;
impl Render for EmptyDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub struct PreviewView {
    state: PreviewState,
    load_task: Option<Task<()>>,
    /// A rendition fetched after the load: fullscreen skipped it, then left.
    rendition_task: Option<Task<()>>,
    /// Bumped whenever new content is applied: keys stateful children
    /// (Markdown views, the CSV table) to the content they show.
    generation: u64,
    fullscreen: bool,
    /// Fullscreen is drawn as a large card over the window, not all of it
    /// (#2435). Only while fullscreen, or about to be.
    modal: bool,
    focus: FocusHandle,
    text_scroll: ScrollHandle,
    /// The CSV table's sideways scroller (`.preview-csv`).
    csv_scroll: ScrollHandle,
    diff_scroll: ScrollHandle,
    folder_scroll: UniformListScrollHandle,
    /// The dock's resize gesture (`domain::dock_resize`): a drag's draft,
    /// saved once when it ends.
    resize: DockResize,
    /// The separator's keyboard focus (`role="separator" tabindex="0"`).
    resize_focus: FocusHandle,
    /// The pointer has rested on the handle for the delay.
    resize_hover: crate::ui::layout::DelayedHover,
    /// What drags the pane to another dock (#2469).
    grip: Option<PaneGrip>,
    /// Where a press on none of the pane's text or controls began.
    pressed: Option<Point<Pixels>>,
    /// The content region's Tab stop (`role="region" tabindex="0"`, a
    /// scroller the keyboard scrolls, WCAG 2.1.1, #797).
    region_focus: FocusHandle,
    /// The last click on the content opened a link (`remember_link_clicks`).
    link_clicked: Arc<AtomicBool>,
    /// The HTML document shown (by load generation).
    document: Option<(u64, Arc<picture::Document>)>,
    /// The plugins' Preview-info sections' own scroll region.
    sections_scroll: ScrollHandle,
    /// The viewport when a resize began: a window resize ends it.
    resize_viewport: Option<Size<Pixels>>,
    /// The docked frame as last laid out: a drag starts from the size on
    /// screen when layout shrank the dock below its preference (#2005).
    frame_bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// The window's viewport at the last render: resolves an Auto dock
    /// where no window is at hand.
    viewport: Size<Pixels>,
    /// The docked picture area as last laid out: renditions are sized for
    /// it. Fullscreen leaves it alone, so leaving fullscreen finds it.
    docked_area: std::rc::Rc<std::cell::Cell<Size<Pixels>>>,
    /// The picture area's centre, for cursor-anchored wheel zoom.
    image_center: std::rc::Rc<std::cell::Cell<Point<Pixels>>>,
    /// Fullscreen zoom and pan, in unscaled pixels (#219, #236).
    zoom: ZoomView,
    /// A press on the zoomed picture: where the pointer last was, and
    /// whether it moved far enough to be a drag rather than a click.
    drag: Option<(Point<Pixels>, bool)>,
    /// The press that just ended was a drag: its click does not toggle.
    drag_ended: bool,
    /// Device pixels per logical pixel where the picture was last drawn.
    image_scale: std::rc::Rc<std::cell::Cell<f32>>,
    /// A load has run long enough to show the spinner (`showPreviewSpinner`).
    spinner: bool,
    /// Arms [`spinner`](Self::spinner) once a load passes the delay.
    spinner_task: Option<Task<()>>,
    /// The Markdown container's width (design px) as last laid out: narrow,
    /// its frontmatter stacks each key above its value.
    markdown_width: std::rc::Rc<std::cell::Cell<f32>>,
    /// Pictures already shown, for an instant revisit (#1014). It decides
    /// which decoded copies GPUI keeps.
    images: PreviewImageCache,
    /// The image files the shown content draws (wire paths): the original,
    /// its rendition, or the image held while the next loads.
    drawn: Vec<String>,
    /// The pictures let go of, their files already forgotten by GPUI's
    /// asset cache: it keys by path, so a kept entry would show an edited
    /// image's old pixels, and every image previewed would stay decoded.
    retired: picture::Retired,
    /// A lineage group row shown in place of a file (`PluginPreviewTarget`):
    /// set by the workspace while nothing is selected.
    target: Option<crate::domain::entry_lineage::LineagePreviewTarget>,
    /// The SCM diff shown in place of the file (`preview/diff.rs`).
    diff: crate::model::git::WorkingDiff,
    diff_task: Option<Task<()>>,
    /// The PDF viewer of the content shown (by load generation).
    pdf: Viewer<pdf::PdfViewer>,
    /// The video player of the content shown (by load generation). It is
    /// dropped, killing its decoders, as soon as another file (or none) is
    /// shown: a hidden preview is not drawn, so `render_body` cannot.
    video: Viewer<video::VideoPlayer>,
    /// The shown Markdown's math: what it asks the helper for (#1393).
    math: math::Typesetter,
    /// The HTML document's zoom, kept across reloads of one file.
    html: html::HtmlState,
    /// Dynamic preview-info sections returned by enabled SDK v4 plugins for
    /// the current subject: `(section_key, package_id, reply)`.
    plugin_info: Vec<(
        String,
        String,
        explorer_platform::installed_plugins::ui_protocol::PreviewInfoReply,
    )>,
    /// The file they are about.
    plugin_info_for: Option<String>,
    plugin_info_gen: u64,
    plugin_info_task: Option<Task<()>>,
    /// [`AppState::provenance_revision`] as the plugin sections have it.
    provenance_seen: u64,
    /// Watches on the shown folder and the lone subfolders its preview
    /// skipped, by wire path: a change below the folder leaves the folder's
    /// own row, and so the subject, as it was (#2311).
    folder_watches: HashMap<String, WatchSlot>,
    _app_state: Subscription,
}

impl EventEmitter<PreviewEvent> for PreviewView {}

/// How long one file's plugin sections may stand under the next file while
/// its own are fetched.
const INFO_HOLD: std::time::Duration = std::time::Duration::from_millis(300);

impl Focusable for PreviewView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Where a key scrolls a region scrolled `y` down of `max`, with `page`
/// showing, as the browser scrolls a focused scroller: an arrow by 40px,
/// Page Up/Down and Space by 87.5% of the page, Home and End to the ends.
/// `None`: not a scrolling key.
fn keyboard_scroll(key: &str, shift: bool, y: f32, max: f32, page: f32) -> Option<f32> {
    let step = (page * 0.875).max(1.);
    let to = match key {
        "down" => y + 40.,
        "up" => y - 40.,
        "pagedown" => y + step,
        "pageup" => y - step,
        "space" if shift => y - step,
        "space" => y + step,
        "home" => 0.,
        "end" => max,
        _ => return None,
    };
    Some(to.clamp(0., max.max(0.)))
}

impl PreviewView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // A closed preview shows nothing: the SVG worker forgets it.
        let owner = cx.entity_id().as_u64();
        cx.on_release(move |this: &mut Self, cx| {
            picture::released(owner, cx);
            let math = AppState::get(cx).math.clone();
            this.math.release(&math, cx);
            this.release_html_page(cx);
        })
        .detach();
        Self {
            state: PreviewState::default(),
            load_task: None,
            rendition_task: None,
            generation: 0,
            fullscreen: false,
            modal: false,
            focus: cx.focus_handle(),
            text_scroll: ScrollHandle::new(),
            csv_scroll: ScrollHandle::new(),
            diff_scroll: ScrollHandle::new(),
            folder_scroll: UniformListScrollHandle::new(),
            resize: DockResize::default(),
            resize_focus: cx.focus_handle().tab_stop(true),
            resize_hover: Default::default(),
            grip: None,
            pressed: None,
            region_focus: cx.focus_handle().tab_stop(true),
            link_clicked: Arc::default(),
            document: None,
            sections_scroll: ScrollHandle::new(),
            resize_viewport: None,
            frame_bounds: std::rc::Rc::new(std::cell::Cell::new(None)),
            viewport: Size::default(),
            docked_area: std::rc::Rc::new(std::cell::Cell::new(Size::default())),
            image_scale: std::rc::Rc::new(std::cell::Cell::new(1.0)),
            image_center: std::rc::Rc::new(std::cell::Cell::new(Point::default())),
            zoom: ZoomView::default(),
            drag: None,
            drag_ended: false,
            spinner: false,
            spinner_task: None,
            markdown_width: std::rc::Rc::new(std::cell::Cell::new(f32::NAN)),
            images: PreviewImageCache::default(),
            drawn: Vec::new(),
            retired: Default::default(),
            target: None,
            diff: Default::default(),
            diff_task: None,
            pdf: None,
            video: None,
            math: math::Typesetter::default(),
            html: html::HtmlState::default(),
            plugin_info: Vec::new(),
            plugin_info_for: None,
            plugin_info_gen: 0,
            plugin_info_task: None,
            provenance_seen: AppState::get(cx).provenance_revision,
            folder_watches: HashMap::new(),
            _app_state: cx.observe_global::<AppState>(|this, cx| {
                let revision = AppState::get(cx).provenance_revision;
                if std::mem::replace(&mut this.provenance_seen, revision) != revision {
                    this.refresh_plugin_info(cx);
                }
            }),
        }
    }

    /// The pane with `grip` moving it.
    pub(crate) fn moved_by(mut self, grip: PaneGrip) -> Self {
        self.grip = Some(grip);
        self
    }

    /// What drags the pane, while it is docked.
    fn grip(&self) -> Option<PaneGrip> {
        self.grip.clone().filter(|_| !self.fullscreen)
    }

    /// A press reached the pane: it can drag it (#2473) unless a control
    /// claimed it ([`keyed::claim_press`]), or it selects text or extends
    /// the selection.
    fn press_empty(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.fullscreen
            || e.modifiers.shift
            || GlobalState::is_text_selection_suppressed(cx)
            || TextSelection::is_selectable_at(e.position, window, cx)
        {
            return;
        }
        GlobalState::suppress_text_selection(cx);
        self.pressed = Some(e.position);
    }

    /// The pointer moved after [`Self::press_empty`]: far enough, and the
    /// pane is dragged.
    fn pull(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(from) = self.pressed else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) || cx.has_active_drag() {
            self.pressed = None;
            return;
        }
        if (e.position - from).magnitude() <= f64::from(DRAG_THRESHOLD) {
            return;
        }
        self.pressed = None;
        if let Some(grip) = self.grip() {
            grip.start(window, cx);
        }
    }

    /// Follows the pointer wherever it goes after a press on the pane.
    fn pull_listeners(&self, cx: &Context<Self>) -> impl IntoElement {
        let (moved, released) = (cx.weak_entity(), cx.weak_entity());
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        moved.update(cx, |p, cx| p.pull(e, window, cx)).ok();
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        released.update(cx, |p, _| p.pressed = None).ok();
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    pub fn subject(&self) -> Option<&PreviewSubject> {
        self.state.subject()
    }

    pub fn content(&self) -> &PreviewContent {
        self.state.content()
    }

    /// The image file the pane draws (wire path): the docked pane draws the
    /// rendition when there is one; fullscreen needs the detail a rendition
    /// lacks, so it draws the original (`needsFullResolution`).
    pub fn image_source(&self) -> Option<&str> {
        match self.content() {
            PreviewContent::Image {
                path, rendition, ..
            } => Some(
                rendition
                    .as_deref()
                    .filter(|_| !self.fullscreen)
                    .unwrap_or(path),
            ),
            PreviewContent::Loading {
                held: Some((path, _)),
            } => Some(path),
            _ => None,
        }
    }

    /// How far the text is scrolled.
    #[cfg(any(test, feature = "test-support"))]
    pub fn text_scroll_offset(&self) -> Point<Pixels> {
        self.text_scroll.offset()
    }

    /// The PDF viewer shown, if any.
    pub fn pdf(&self) -> Option<&Entity<pdf::PdfViewer>> {
        self.pdf.as_ref().map(|(_, viewer, _)| viewer)
    }

    /// The video player shown, if any.
    pub fn video(&self) -> Option<&Entity<video::VideoPlayer>> {
        self.video.as_ref().map(|(_, player, _)| player)
    }

    /// A load (or its rendition) is still running.
    pub fn is_loading(&self) -> bool {
        self.state.is_loading() || self.rendition_task.is_some()
    }

    /// Whether the preview is a large card over the window.
    pub fn is_modal(&self) -> bool {
        self.modal
    }

    pub(super) fn set_modal(&mut self, on: bool) {
        self.modal = on;
    }

    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    /// Gives the keyboard to the dock's separator, where its arrows step the
    /// dock (the WebView's Tab stop; `preview-resize-contract.spec.ts`
    /// focuses it the same way). A press on it never takes the keyboard.
    pub fn focus_separator(&self, window: &mut Window, cx: &mut App) {
        self.resize_focus.focus(window, cx);
    }

    /// A resize gesture owns the dock (`.preview-pane.resizing`).
    pub fn is_resizing(&self, settings: &Settings) -> bool {
        self.resize.is_resizing(&self.dock_source(settings))
    }

    /// The resize source as the settings read now, at the dock's edge for
    /// the last drawn viewport.
    fn dock_source(&self, settings: &Settings) -> Source {
        let position = settings.dock_mode().resolve(
            f32::from(self.viewport.width),
            f32::from(self.viewport.height),
        );
        dock_source(settings, position)
    }

    /// Ends a resize gesture, saving its moved draft (`owner.cancel`): the
    /// release, a window blur or resize, a zoom change, fullscreen, the
    /// preview hidden.
    pub fn end_resize(&mut self, cx: &mut Context<Self>) {
        let source = self.dock_source(&AppState::get(cx).settings);
        self.resize_viewport = None;
        let active = self.resize.is_resizing(&source);
        if let Some(commit) = self.resize.end(&source) {
            save_dock_size(commit, cx);
        }
        if active {
            cx.notify();
        }
    }

    /// The window was resized: a gesture's coordinates no longer hold.
    pub fn viewport_changed(&mut self, viewport: Size<Pixels>, cx: &mut Context<Self>) {
        if self
            .resize_viewport
            .is_some_and(|started| started != viewport)
        {
            self.end_resize(cx);
        }
    }

    /// Name and type badge of the header.
    pub fn header(&self) -> Option<(String, String)> {
        if let Some(t) = self.target() {
            return Some((t.title.clone(), t.type_label.to_string()));
        }
        self.subject().map(|s| {
            (
                wire::display(&s.name),
                file_types::type_label(&s.name, s.is_dir),
            )
        })
    }

    /// The info rows under the content (Size, Pixels, Modified).
    pub fn info(&self) -> Vec<InfoRow> {
        if let Some(t) = self.target() {
            return t
                .details
                .iter()
                .map(|(label, value)| InfoRow {
                    label,
                    value: value.clone(),
                })
                .collect();
        }
        let Some(s) = self.subject() else {
            return Vec::new();
        };
        let (pixels, picture) = match self.content() {
            PreviewContent::Image { pixels, .. } => (*pixels, true),
            PreviewContent::Loading { .. } => (None, true),
            _ => (None, false),
        };
        let modified = s
            .mtime_secs
            .map(|secs| compact_relative_time(AppState::now_ms() - secs * 1000))
            .unwrap_or_default();
        info_rows(s.kind(), s.size, pixels, picture, modified)
    }

    /// The lineage group the pane shows, when no file is.
    pub fn target(&self) -> Option<&crate::domain::entry_lineage::LineagePreviewTarget> {
        self.target.as_ref().filter(|_| self.subject().is_none())
    }

    /// Shows a lineage group (`None`: the file or the empty state).
    pub fn show_target(
        &mut self,
        target: Option<crate::domain::entry_lineage::LineagePreviewTarget>,
        cx: &mut Context<Self>,
    ) {
        if self.target != target {
            self.target = target;
            cx.notify();
        }
    }

    /// Shows `subject` (None for the empty state), loading it if needed.
    pub fn show(&mut self, subject: Option<PreviewSubject>, cx: &mut Context<Self>) {
        let shows = subject
            .as_ref()
            // The helper's documents: a picture, a PDF's pages, a Markdown
            // file's formulas, an HTML page. Their jobs stop once it is
            // not shown.
            .filter(|s| {
                matches!(
                    s.kind(),
                    PreviewKind::Image
                        | PreviewKind::Pdf
                        | PreviewKind::Markdown
                        | PreviewKind::Html
                )
            })
            .map(|s| s.path.clone());
        picture::shown(cx.entity_id().as_u64(), shows.as_deref(), cx);
        if subject.is_none() {
            // The file went away (deleted, deselected): leave fullscreen
            // and give the keyboard back to the file list.
            if std::mem::take(&mut self.fullscreen) {
                self.modal = false;
                cx.emit(PreviewEvent::ExitedFullscreen);
            }
        }
        let changed = self.state.subject() != subject.as_ref();
        if changed || subject.is_none() {
            // Another file, or none (deselected, the preview hidden): the
            // video stops and its decoders are killed now, not at the next
            // draw, which a hidden preview never gets.
            self.video = None;
        }
        let other_file = self.state.subject().map(|s| &s.path) != subject.as_ref().map(|s| &s.path);
        if other_file || subject.is_none() {
            // As the HTML page's tiles go (a rewrite of the same file keeps
            // them under the new page until it lands).
            self.release_html_page(cx);
            self.folder_watches.clear();
        }
        if changed {
            // Each picture opens at fit.
            self.zoom = ZoomView::default();
        }
        let remembered = subject
            .as_ref()
            .filter(|_| changed)
            .and_then(|s| self.remembered(s));
        // `loadPreview`: previewing a file works in its folder, for the
        // Recent ranking (#754: it also brings back a dismissed row), on a
        // revisit as on a load.
        let record = |subject: &PreviewSubject, cx: &mut Context<Self>| {
            if !subject.is_dir {
                let file = subject.path.clone();
                AppState::update_history(cx, [crate::model::history::Op::FileAction { file }]);
            }
        };
        match (subject, remembered) {
            (Some(subject), Some(content)) => {
                // A revisit: the picture is at hand, so no load and no
                // loading frame.
                record(&subject, cx);
                self.load_task = None;
                self.rendition_task = None;
                self.state.show_ready(subject, content);
                self.generation += 1;
            }
            (subject, _) => {
                if let Some(load) = self.state.show(subject) {
                    record(&load.subject, cx);
                    self.start_load(load, cx);
                }
            }
        }
        self.track_drawn(cx);
        self.sync_spinner(cx);
        if changed || self.state.subject().is_none() {
            self.refresh_plugin_info(cx);
        }
        if changed {
            self.text_scroll.set_offset(point(px(0.), px(0.)));
            self.csv_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        }
    }

    /// Queries enabled SDK v4 packages that declare `contributes.previewInfo`
    /// matching the current subject. Stale replies are dropped via
    /// `self.plugin_info_gen`. The sections shown stay until the new ones are
    /// there, so nothing flashes from file to file, but not for longer than
    /// [`INFO_HOLD`].
    fn refresh_plugin_info(&mut self, cx: &mut Context<Self>) {
        self.plugin_info_gen = self.plugin_info_gen.wrapping_add(1);
        self.plugin_info_task = None;
        let Some(subject) = self.state.subject().cloned() else {
            self.plugin_info.clear();
            return;
        };
        let providers =
            crate::ui::plugins::preview_info_providers(&subject.path, subject.is_dir, cx);
        if providers.is_empty() {
            self.plugin_info.clear();
            return;
        }
        let gen = self.plugin_info_gen;
        let payload = serde_json::json!({
            "path": subject.path,
            "name": wire::display(&subject.name),
            "kind": if subject.is_dir { "directory" } else { "file" },
        });
        let packages = AppState::get(cx).packages.clone();
        let calls: Vec<_> = providers
            .into_iter()
            .map(|(pkg_id, _pkg_name, decl)| {
                let key = format!("{pkg_id}:{}", decl.id);
                let fut = packages.invoke(
                    "preview".into(),
                    pkg_id.clone(),
                    decl.method,
                    payload.clone(),
                );
                (key, pkg_id, fut)
            })
            .collect();
        let hold = cx.background_executor().timer(INFO_HOLD);
        cx.spawn(async move |this, cx| {
            hold.await;
            let _ = this.update(cx, |this, cx| {
                if this.plugin_info_gen == gen
                    && this.plugin_info_for.as_ref() != Some(&subject.path)
                {
                    this.plugin_info.clear();
                    cx.notify();
                }
            });
        })
        .detach();
        let path = payload["path"].as_str().map(str::to_string);
        self.plugin_info_task = Some(cx.spawn(async move |this, cx| {
            let mut replies = Vec::new();
            for (key, pkg_id, fut) in calls {
                if let Ok(val) = fut.await {
                    if val.is_null() {
                        continue;
                    }
                    if let Ok(reply) = serde_json::from_value::<
                        explorer_platform::installed_plugins::ui_protocol::PreviewInfoReply,
                    >(val)
                    {
                        if reply.validate().is_ok() {
                            replies.push((key, pkg_id, reply));
                        }
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                if this.plugin_info_gen != gen {
                    return;
                }
                this.plugin_info = replies;
                this.plugin_info_for = path;
                cx.notify();
            });
        }));
    }

    /// The remembered picture for `subject`, as content to show: the
    /// original fullscreen, else this dock's rendition or the original.
    fn remembered(&mut self, subject: &PreviewSubject) -> Option<PreviewContent> {
        if subject.kind() != PreviewKind::Image {
            return None;
        }
        let edge = Variant::Edge(self.docked_edge());
        let wanted: &[Variant] = if self.fullscreen {
            &[Variant::Original]
        } else if preview::may_have_rendition(&subject.path) {
            &[edge, Variant::Original]
        } else {
            &[Variant::Original]
        };
        let hit = self
            .images
            .lookup(&subject.path, image_version(subject), wanted)?;
        Some(PreviewContent::Image {
            path: subject.path.clone(),
            pixels: hit.pixels,
            rendition: match hit.variant {
                Variant::Edge(_) => Some(hit.source),
                Variant::Original => None,
            },
        })
    }

    /// The rendition edge for the dock's picture area (the default bucket
    /// before it was laid out).
    fn docked_edge(&self) -> u32 {
        let area = self.docked_area.get();
        preview::rendition_max_edge(
            f32::from(area.width),
            f32::from(area.height),
            self.image_scale.get(),
        )
    }

    /// Remembers the picture shown: its rendition, made for `edge`, when it
    /// has one, else (or with no `edge`) the original. The cache counts what
    /// its decode produced once that is done ([`Self::measure_images`]).
    fn remember(&mut self, edge: Option<u32>, cx: &mut App) {
        let (
            Some(subject),
            PreviewContent::Image {
                path,
                pixels,
                rendition,
            },
        ) = (self.state.subject(), self.state.content())
        else {
            return;
        };
        let (source, variant) = match (rendition, edge) {
            (Some(made), Some(edge)) => (made, Variant::Edge(edge)),
            _ => (path, Variant::Original),
        };
        let image = CachedImage {
            source: source.clone(),
            pixels: *pixels,
            variant,
        };
        let dropped = self
            .images
            .store(&subject.path, image_version(subject), image);
        self.forget(dropped.stale, cx);
        self.forget_undrawn(dropped.evicted, cx);
    }

    /// Drops the decoded copies of `sources`.
    fn forget(&mut self, sources: Vec<String>, cx: &mut App) {
        for source in sources {
            self.retired.extend(picture::forget(&source, cx));
        }
    }

    /// The same, but for what the pane still draws: that goes when it stops
    /// drawing it.
    fn forget_undrawn(&mut self, mut sources: Vec<String>, cx: &mut App) {
        sources.retain(|s| !self.drawn.contains(s));
        self.forget(sources, cx);
    }

    /// Records what the shown content draws, dropping the decoded copies
    /// of what it no longer draws unless the revisit cache keeps them.
    fn track_drawn(&mut self, cx: &mut App) {
        let now: Vec<String> = match self.state.content() {
            PreviewContent::Image {
                path, rendition, ..
            } => std::iter::once(path.clone())
                .chain(rendition.clone())
                .collect(),
            PreviewContent::Loading {
                held: Some((source, _)),
            } => vec![source.clone()],
            _ => Vec::new(),
        };
        let mut gone = std::mem::replace(&mut self.drawn, now);
        gone.retain(|s| !self.images.holds(s));
        self.forget_undrawn(gone, cx);
    }

    /// Arms the spinner while a load runs (`showPreviewSpinner`): it shows
    /// once loading has lasted [`preview::SPINNER_DELAY`], so a quick load
    /// never flashes it, and goes when nothing loads. A load superseding
    /// another keeps the running delay.
    fn sync_spinner(&mut self, cx: &mut Context<Self>) {
        if !self.state.is_loading() {
            self.spinner = false;
            self.spinner_task = None;
            return;
        }
        if self.spinner || self.spinner_task.is_some() {
            return;
        }
        let delay = cx.background_executor().timer(preview::SPINNER_DELAY);
        self.spinner_task = Some(cx.spawn(async move |this, cx| {
            delay.await;
            this.update(cx, |this, cx| {
                this.spinner_task = None;
                if this.state.is_loading() {
                    this.spinner = true;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// The preview was hidden: forget every remembered picture. The
    /// workspace drops them from the atlas at its next render.
    pub fn release_images(&mut self, cx: &mut App) {
        let sources = self.images.clear();
        self.forget(sources, cx);
    }

    fn start_load(&mut self, load: PreviewLoad, cx: &mut Context<Self>) {
        let PreviewLoad { ticket, subject } = load;
        let read = AppState::get(cx).preview_loader.load(subject);
        let job = cx.background_executor().spawn(read);
        let max_edge = self.docked_edge();
        // Fullscreen draws the original (`needsFullResolution`): a rendition
        // would only delay it. Leaving fullscreen fetches one.
        let fullscreen = self.fullscreen;
        self.rendition_task = None;
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let mut content = job.await;
            if let PreviewContent::Image {
                path,
                pixels,
                rendition,
                ..
            } = &mut content
            {
                if !fullscreen && preview::wants_rendition(path, *pixels, max_edge) {
                    *rendition = model::rendition(path.clone(), max_edge).await;
                }
            }
            this.update(cx, |this, cx| {
                if this.state.apply(ticket, content) {
                    this.generation += 1;
                    this.remember(Some(max_edge), cx);
                    this.track_drawn(cx);
                    this.watch_folder(cx);
                    this.sync_spinner(cx);
                    if fullscreen {
                        this.fetch_missing_rendition(cx);
                    }
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Watches every folder the shown listing was read through. A listing
    /// that failed keeps the last ones, so it is read again once they change.
    fn watch_folder(&mut self, cx: &mut Context<Self>) {
        let Some(levels) = self.state.folder_levels() else {
            return;
        };
        watch_slot::reconcile(&mut self.folder_watches, levels, |path| {
            let pending = AppState::get(cx).watcher.registration(&wire::native(path));
            let registration = AppState::spawn_registration(cx, pending);
            WatchSlot::listen(
                registration,
                preview::FOLDER_RELOAD_DEBOUNCE,
                Landing::Quiet,
                cx,
                |this, cx| {
                    if let Some(load) = this.state.reload() {
                        this.start_load(load, cx);
                    }
                },
            )
        });
    }

    pub fn set_fullscreen(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let on = on && self.subject().is_some();
        if on == self.fullscreen {
            return;
        }
        // Entering or leaving fullscreen ends a resize, keeping its draft.
        self.end_resize(cx);
        self.fullscreen = on;
        self.zoom = ZoomView::default();
        self.drag = None;
        if on {
            self.focus.focus(window, cx);
            // Fullscreen draws the original: remember it too.
            if !self.state.is_loading() {
                self.remember(None, cx);
            }
        } else {
            self.modal = false;
            cx.emit(PreviewEvent::ExitedFullscreen);
            self.fetch_missing_rendition(cx);
        }
        cx.notify();
    }

    /// Fetches the docked picture's rendition when its load ran fullscreen
    /// and so skipped one: on leaving fullscreen, or once a load still
    /// running then lands. It lands only on that image, still shown.
    fn fetch_missing_rendition(&mut self, cx: &mut Context<Self>) {
        if self.fullscreen || self.state.is_loading() {
            return;
        }
        let PreviewContent::Image {
            path,
            pixels,
            rendition: None,
        } = self.state.content()
        else {
            return;
        };
        let max_edge = self.docked_edge();
        if !preview::wants_rendition(path, *pixels, max_edge) {
            return;
        }
        let path = path.clone();
        let fetch = model::rendition(path.clone(), max_edge);
        self.rendition_task = Some(cx.spawn(async move |this, cx| {
            let made = fetch.await;
            this.update(cx, |this, cx| {
                this.rendition_task = None;
                if let Some(made) = made {
                    if this.state.add_rendition(&path, made) {
                        this.remember(Some(max_edge), cx);
                        this.track_drawn(cx);
                        this.generation += 1;
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.fullscreen {
            return;
        }
        let ks = &e.keystroke;
        if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
            return;
        }
        let kind = self
            .subject()
            .map_or(PreviewKind::Unsupported, |s| s.kind());
        if let Some(viewer) = self.pdf().cloned() {
            // The PDF's keys come first: fullscreen Left/Right select pages
            // before anything else (#1010). A focused toolbar button or link
            // keeps its keys; only Escape still leaves fullscreen.
            if viewer.read(cx).control_focused(window) {
                if ks.key != "escape" {
                    return;
                }
            } else if viewer.update(cx, |v, cx| v.key(ks, false, cx)) {
                cx.stop_propagation();
                return;
            }
        }
        if let Some(player) = self.video().cloned() {
            // The player's keys come first: fullscreen Left/Right seek, Space
            // plays. With the keyboard in the player it has had them already;
            // only Escape is left for the preview.
            if player.read(cx).contains_focus(window, cx) {
                if ks.key != "escape" {
                    return;
                }
            } else if player.update(cx, |p, cx| p.key(ks, KeyTarget::Surface, e.is_held, cx)) {
                cx.stop_propagation();
                return;
            }
        }
        if kind == PreviewKind::Image || kind.is_text() {
            // `+` arrives as `=` with Shift; its character names it.
            let key = ks
                .key_char
                .as_deref()
                .filter(|c| matches!(*c, "+" | "-" | "_" | "=" | "0"))
                .unwrap_or(&ks.key);
            // Zoomed text never pans: Left/Right keep stepping (#1039).
            let panning = if kind.is_text() {
                ZoomView::default()
            } else {
                self.zoom
            };
            if let Some(action) = image_zoom::zoom_key(key, panning) {
                self.zoom = image_zoom::apply_key(self.zoom, action);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        match fullscreen_key(&ks.key, kind) {
            Some(FullscreenKey::Exit) => self.set_fullscreen(false, window, cx),
            Some(FullscreenKey::Step(delta)) => cx.emit(PreviewEvent::StepSibling(delta)),
            Some(FullscreenKey::Scroll(dy)) => {
                let off = self.text_scroll.offset();
                let max = self.text_scroll.max_offset().y;
                let y = (off.y - px(dy * Tokens::get(cx).scale)).clamp(-max, px(0.));
                self.text_scroll.set_offset(point(off.x, y));
                cx.notify();
            }
            None => return,
        }
        cx.stop_propagation();
    }

    // ── Rendering ─────────────────────────────────────────────────────────

    fn render_empty(&self, text: &'static str, tk: &Tokens) -> AnyElement {
        div()
            .id("preview-empty")
            .test_support()
            .aria_label(text)
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(tk.px(8.))
            .text_size(tk.text_px(13.))
            .text_color(tk.c(|t| t.text_tertiary))
            .child(
                Icon::new(IconName::File)
                    .with_size(tk.px(40.))
                    .text_color(tk.c(|t| t.text_tertiary.mix_transparent(25.0))),
            )
            .child(text)
            .into_any_element()
    }

    /// Dots at the pane's top edge, seen while the pointer is over it, that
    /// drag it to another dock whatever it shows (#2469): `below` the edge,
    /// clear of a resize handle there.
    fn move_handle(&self, below: Pixels, tk: &Tokens) -> Option<AnyElement> {
        let grip = self.grip()?;
        let ink = tk.c(|t| t.text_secondary);
        let dots = || {
            let dot = || div().size(tk.px(2.)).rounded_full().bg(ink);
            div().flex().gap(tk.px(3.)).children((0..5).map(|_| dot()))
        };
        let handle = div()
            .id("preview-move")
            .test_support()
            .aria_label("Move Preview Pane")
            .w(tk.px(40.))
            .h(tk.px(12.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(tk.px(2.))
            .rounded(tk.radius(crate::ui::settings::RADIUS_SM))
            .bg(solid_background(tk))
            .opacity(0.)
            .group_hover(FRAME_GROUP, |s| s.opacity(1.))
            .cursor(CursorStyle::OpenHand)
            .gtk_tooltip("Drag to move the preview")
            // Never the content's press under it, nor the keyboard's focus.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation()
            })
            .children([dots(), dots()]);
        let row = div().absolute().top(below).left_0().right_0();
        Some(
            row.flex()
                .justify_center()
                .child(grip.on(handle))
                .into_any_element(),
        )
    }

    /// `.preview-header`: the name (14px semibold) over an uppercase accent
    /// pill naming the type, above a divider. A wide, short dock keeps them
    /// on one row so the content keeps its height.
    /// `row_limit`: a top or bottom dock's header column, at most this
    /// wide (`domain::preview::vertical_header_limit`); `None` stacks it.
    fn render_header(&self, row_limit: Option<f32>, tk: &Tokens) -> Option<AnyElement> {
        let (name, badge) = self.header()?;
        let path: SharedString = self
            .subject()
            .map(|s| wire::display(&s.path))
            .or_else(|| self.target().map(|t| t.title.clone()))
            .unwrap_or_default()
            .into();
        let accent = tk.t.accent;
        Some(
            div()
                .id("preview-header")
                .test_support()
                .flex()
                .min_w_0()
                // `.preview-header`'s rule stays in a top or bottom dock,
                // so it runs on under the info column's.
                .border_b_1()
                .border_color(tk.c(|t| t.divider.over(t.background)))
                .map(|d| match row_limit {
                    None => d
                        .flex_none()
                        .flex_col()
                        .items_start()
                        .gap(tk.px(6.))
                        .pt(tk.px(16.))
                        .px(tk.px(info_inset(false)))
                        .pb(tk.px(14.)),
                    Some(limit) => d
                        .flex_shrink_0()
                        .max_w(tk.px(limit))
                        .items_center()
                        .gap(tk.px(8.))
                        .px(tk.px(info_inset(true)))
                        .py(tk.px(8.)),
                })
                .when(tk.bevel.is_some() && row_limit.is_none(), |d| {
                    d.gap(tk.px(1.)).px(tk.px(10.)).py(tk.px(7.))
                })
                .map(|d| bevel::strip(d, tk))
                .child(
                    chrome::file_name(tk)
                        .aria_label(name.clone())
                        .text_color(tk.c(|t| t.text_primary))
                        .gtk_tooltip(path.clone())
                        .child(name),
                )
                .child(
                    chrome::type_badge("preview-type", accent, accent.mix_transparent(12.0), tk)
                        .aria_label(badge.clone())
                        .flex_none()
                        // Stacked, the `inline-flex` pill wraps its words
                        // in a narrow pane; beside the info it keeps one
                        // line (`.vertical` `.preview-type-badge`).
                        .map(|d| match row_limit {
                            None => d.max_w_full(),
                            Some(_) => d.whitespace_nowrap(),
                        })
                        .child({
                            let text = chrome::badge_text(&badge, tk);
                            text.clone().test_text(text)
                        }),
                )
                .into_any_element(),
        )
    }

    /// `.preview-info`: 11px rows, label in `--text-tertiary` and value in
    /// `--text-secondary` at the right. Docked right, each row has 8px/16px
    /// padding over a divider (none under the last: a 34px pitch); a top or
    /// bottom dock stacks them unruled, 2px apart, inside 8px/12px.
    fn render_info(&self, vertical: bool, tk: &Tokens) -> AnyElement {
        let rows = self.info();
        let last = rows.len().saturating_sub(1);
        div()
            .id("preview-info")
            .test_support()
            .flex()
            .flex_col()
            .flex_none()
            .when(vertical, |d| {
                // `minmax(0, 1fr)`: the rest of the row, labels at its
                // start and values at its end.
                d.flex_1()
                    .min_w_0()
                    .justify_center()
                    .gap(tk.px(2.))
                    .px(tk.px(info_inset(true)))
                    .py(tk.px(8.))
                    .border_b_1()
                    .border_color(tk.c(|t| t.divider))
            })
            .when(!vertical, |d| {
                d.border_t_1().border_color(tk.c(|t| t.divider))
            })
            .map(|d| bevel::strip(d, tk))
            .when(tk.bevel.is_some() && !vertical, |d| d.py(tk.px(5.)))
            .text_size(tk.text_px(11.))
            .line_height(relative(1.5))
            .whitespace_nowrap()
            .children(rows.into_iter().enumerate().map(|(i, row)| {
                div()
                    .id(SharedString::from(format!("preview-info-{}", row.label)))
                    .test_support()
                    .aria_label(format!("{}: {}", row.label, row.value))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(tk.px(8.))
                    .min_w_0()
                    .when(!vertical, |d| {
                        d.px(tk.px(info_inset(false)))
                            .py(tk.px(8.))
                            .when(i < last, |d| {
                                d.border_b_1().border_color(tk.c(|t| t.divider))
                            })
                            // One block of lines, as in a properties sheet.
                            .when(tk.bevel.is_some(), |d| {
                                d.px(tk.px(10.)).py(tk.px(2.)).border_b_0()
                            })
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "preview-info-label-{}",
                                row.label
                            )))
                            .test_support()
                            .flex_none()
                            .text_color(tk.c(|t| match tk.bevel {
                                Some(b) => b.idle_ink,
                                None => t.text_tertiary,
                            }))
                            .child(row.label),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(row.value.clone().test_text(row.value)),
                    )
            }))
            .into_any_element()
    }

    /// `.preview-sections`: the plugins' Preview-info sections, drawn from
    /// their data at the host's inset across the pane's width, above a
    /// divider. Docked right the region is sized by the pane alone
    /// (`flex: 0 1 min(40%, 24rem)`) and longer sections scroll inside it;
    /// a top or bottom dock gives it the height its content needs, and it
    /// yields (scrolling) before the content's floor.
    /// A file of a plugin's section: its picture, name and place.
    fn info_file(
        &self,
        id: SharedString,
        file: &explorer_platform::installed_plugins::ui_protocol::PreviewInfoFile,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::domain::thumbnails::{ThumbForm, ThumbKey, TileSize};
        const SIDE: f32 = 36.;
        let picture = file.path.as_ref().and_then(|path| {
            let key = ThumbKey {
                path: path.clone(),
                // Read again whenever provenance changes: a rewritten input
                // is a recorded change.
                version: (None, self.provenance_seen as u32, 0),
                size: TileSize {
                    display: SIDE as u32,
                    generate: 128,
                    quality: 80,
                },
                form: ThumbForm::Full,
            };
            crate::ui::thumbnails::request(&key, cx.entity_id(), cx)
        });
        let hover = tk.c(|t| t.hover.over(t.background));
        div()
            .id(id)
            .test_support()
            .aria_label(file.label.clone())
            .flex()
            .items_center()
            .gap(tk.px(8.))
            .p(tk.px(4.))
            .rounded(tk.radius(4.))
            .when_some(file.path.clone(), |d, path| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_mouse_down(MouseButton::Left, keyed::claim_press)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(PreviewEvent::ShowFile(path.clone()));
                    }))
            })
            .when_some(file.description.clone(), |d, text| d.gtk_tooltip(text))
            .child(
                div()
                    .flex_none()
                    .size(tk.px(SIDE))
                    .rounded(tk.radius(3.))
                    .overflow_hidden()
                    .bg(hover)
                    .children(
                        picture.map(|p| img(p).size_full().object_fit(gpui_kit::ObjectFit::Cover)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .child(file.label.clone().test_text(file.label.clone())),
                    )
                    .children(file.detail.clone().map(|detail| {
                        div()
                            .truncate()
                            .text_color(tk.c(|t| t.text_tertiary))
                            .child(detail.clone().test_text(detail))
                    })),
            )
            .into_any_element()
    }

    fn render_sections(
        &self,
        sections: Vec<(String, InfoSection)>,
        dynamic: &[(
            String,
            String,
            explorer_platform::installed_plugins::ui_protocol::PreviewInfoReply,
        )],
        vertical: bool,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let inset = tk.px(info_inset(vertical));
        let dynamic_els: Vec<AnyElement> = dynamic
            .iter()
            .map(|(key, pkg_id, reply)| {
                let id = |part: String| SharedString::from(format!("preview-section-{key}{part}"));
                let pkg = pkg_id.clone();
                div()
                    .id(id(String::new()))
                    .test_support()
                    .flex()
                    .flex_col()
                    .py(tk.px(10.))
                    .px(inset)
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(
                        div()
                            .id(id("-heading".into()))
                            .test_support()
                            .mb(tk.px(6.))
                            .text_size(tk.text_px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_primary))
                            .child(reply.heading.clone().test_text(reply.heading.clone())),
                    )
                    .children(reply.paragraphs.iter().enumerate().map(|(i, text)| {
                        div()
                            .id(id(format!("-text-{i}")))
                            .test_support()
                            .aria_label(text.clone())
                            .mb(tk.px(6.))
                            .child(text.clone().test_text(text.clone()))
                    }))
                    .child(div().flex().flex_col().gap(tk.px(4.)).children(
                        reply.rows.iter().enumerate().map(|(i, row)| {
                            div()
                                .id(id(format!("-row-{i}")))
                                .test_support()
                                .aria_label(format!("{}: {}", row.label, row.value))
                                .flex()
                                .gap(tk.px(8.))
                                .min_w_0()
                                .child(
                                    div()
                                        .flex_none()
                                        .w(tk.px(96.))
                                        .text_color(tk.c(|t| t.text_tertiary))
                                        .child(row.label.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(row.value.clone().test_text(row.value.clone())),
                                )
                        }),
                    ))
                    .when(!reply.files.is_empty(), |d| {
                        d.children(reply.files_label.clone().map(|label| {
                            div()
                                .mt(tk.px(10.))
                                .mb(tk.px(2.))
                                .text_color(tk.c(|t| t.text_tertiary))
                                .child(label)
                        }))
                        .children(reply.files.iter().enumerate().map(|(i, file)| {
                            self.info_file(id(format!("-file-{i}")), file, tk, cx)
                        }))
                    })
                    .when(!reply.actions.is_empty(), |d| {
                        d.child(
                            div()
                                .mt(tk.px(8.))
                                .flex()
                                .flex_wrap()
                                .gap(tk.px(6.))
                                .children(reply.actions.iter().map(|act| {
                                    let action = act.action.clone();
                                    let pkg_id = pkg.clone();
                                    let btn_id = id(format!("-action-{}", act.id));
                                    crate::ui::settings::text_button(btn_id, act.label.clone(), tk)
                                        .test_support()
                                        .on_mouse_down(MouseButton::Left, keyed::claim_press)
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.emit(PreviewEvent::RunPluginAction {
                                                package_id: pkg_id.clone(),
                                                action: action.clone(),
                                            });
                                        }))
                                })),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        let scroller =
            div()
                .id("preview-sections")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.sections_scroll)
                .when(
                    crate::ui::scrollbar::shows(&self.sections_scroll, true),
                    |d| d.pr(tk.px(tk.scrollbar().gutter)),
                )
                .child(
                    div()
                        .id("preview-sections-content")
                        .test_support()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .children(sections.into_iter().map(|(key, section)| {
                            // `DemoPreviewInfo.svelte`: 10px by the inset, a 13px
                            // semibold heading, 12px paragraphs and a 6rem label
                            // column.
                            let id = |part: String| {
                                SharedString::from(format!("preview-section-{key}{part}"))
                            };
                            div()
                                .id(id(String::new()))
                                .test_support()
                                .flex()
                                .flex_col()
                                .py(tk.px(10.))
                                .px(inset)
                                .text_size(tk.text_px(12.))
                                .text_color(tk.c(|t| t.text_secondary))
                                .child(
                                    div()
                                        .id(id("-heading".into()))
                                        .test_support()
                                        .mb(tk.px(6.))
                                        .text_size(tk.text_px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tk.c(|t| t.text_primary))
                                        .child(section.heading),
                                )
                                .children(section.paragraphs.into_iter().enumerate().map(
                                    |(i, text)| {
                                        div()
                                            .id(id(format!("-text-{i}")))
                                            .test_support()
                                            .aria_label(text.clone())
                                            .mb(tk.px(6.))
                                            .child(text)
                                    },
                                ))
                                .child(div().flex().flex_col().gap(tk.px(4.)).children(
                                    section.rows.into_iter().enumerate().map(
                                        |(i, (label, value))| {
                                            div()
                                                .id(id(format!("-row-{i}")))
                                                .test_support()
                                                .aria_label(format!("{label}: {value}"))
                                                .flex()
                                                .gap(tk.px(8.))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .w(tk.px(96.))
                                                        .text_color(tk.c(|t| t.text_tertiary))
                                                        .child(label),
                                                )
                                                .child(div().flex_1().min_w_0().child(value))
                                        },
                                    ),
                                ))
                        }))
                        .children(dynamic_els),
                );
        div()
            .relative()
            .map(|d| {
                if vertical {
                    d.flex_shrink(1.)
                } else {
                    d.flex_basis(relative(SECTIONS_SHARE))
                        .max_h(tk.px(SECTIONS_MAX))
                        .flex_shrink(1.)
                }
            })
            .min_h_0()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(tk.c(|t| t.divider))
            .child(scroller)
            .child(crate::ui::scrollbar::vertical(
                "preview-sections-vbar",
                &self.sections_scroll,
                tk,
            ))
            .into_any_element()
    }

    /// The text scrollers' 16px padding; `gutter` keeps the docked bar's
    /// strip clear on the right (`.preview-content { overflow: auto }`
    /// lays its content out beside the scrollbar).
    fn text_padding<E: Styled>(d: E, gutter: bool, tk: &Tokens) -> E {
        let d = d.p(tk.px(16.));
        if gutter {
            d.pr(tk.px(16. + tk.scrollbar().gutter))
        } else {
            d
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_text(
        &self,
        text: &str,
        tokens: Option<&[crate::domain::syntax::LineTokens]>,
        code: bool,
        gutter: bool,
        font: f32,
        tk: &Tokens,
        cx: &App,
    ) -> AnyElement {
        let dark = tk.t.dark;
        let color = if code {
            crate::ui::theme::hsla(crate::domain::syntax::TokenKind::Plain.color(dark))
        } else {
            tk.c(|t| t.text_secondary)
        };
        let line_h = tk.px(font * TEXT_LINE_HEIGHT);
        div()
            .id(if code { "preview-code" } else { "preview-text" })
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.text_scroll)
            .map(|d| Self::text_padding(d, gutter, tk))
            .font_family(crate::ui::theme::mono_stack(
                crate::ui::theme::MonoStack::Preview,
                cx,
            ))
            .font_features(crate::ui::theme::no_ligatures())
            .word_break(gpui_kit::WordBreak::BreakAll)
            .text_size(tk.text_px(font))
            .line_height(line_h)
            .text_color(color)
            .children(text.split('\n').enumerate().map(|(i, line)| {
                let styled = StyledText::new(SharedString::from(line.to_string()));
                let styled = match tokens.and_then(|t| t.get(i)) {
                    Some(runs) => styled.with_highlights(markdown::line_highlights(runs, dark)),
                    None => styled,
                };
                div()
                    .id(("preview-line", i))
                    .test_support()
                    .w_full()
                    .min_h(line_h)
                    .whitespace_normal()
                    .child(styled.test_text(line.to_string()))
            }))
            .into_any_element()
    }

    /// A Markdown document under its frontmatter properties panel
    /// (`.md-properties`): key and value columns, list values as pills.
    fn render_markdown(
        &self,
        properties: &[Property],
        view: TextView,
        gutter: bool,
        font: f32,
        tk: &Tokens,
    ) -> AnyElement {
        // `.preview-markdown`: secondary text at a 1.65 line height.
        let view = div()
            .w_full()
            .text_color(tk.c(|t| t.text_secondary))
            .line_height(relative(markdown::LINE_HEIGHT))
            .child(self.remember_link_clicks(view).selectable(true));
        if properties.is_empty() {
            return self.render_document(view, gutter, font, tk);
        }
        // `@container preview-markdown (width < 202px)`: from the width
        // laid out last; a change redraws at once.
        let stacked = frontmatter::stacks(self.markdown_width.get());
        // WebKit lays the rows out on fractional pixels (`padding: 3px 0`
        // is 4.5px at 150%) and snaps only their edges; GPUI rounds each
        // length. So the paddings take GPUI's rounding (down at a half),
        // the card at least WebKit's height for one line a row, and the
        // rows share what the rounding lost (PIX-4(a)). A wrapped or
        // stacked value is taller than that and grows the card instead.
        let z = tk.scale;
        let rows: f32 = properties
            .iter()
            .map(|p| match p {
                Property::Scalar { .. } => 6.,
                Property::Sequence { .. } => 8.,
            })
            .map(|pad| font * markdown::LINE_HEIGHT + pad)
            .sum();
        let card = px(rows * z + properties.len() as f32 + 1.) + tk.px(8.) * 2.;
        let panel = div()
            .id("preview-properties")
            .test_support()
            .aria_label("Properties")
            .w_full()
            .mb(tk.px(14.))
            .px(tk.px(10.))
            .py(tk.px(8.))
            // Inside `.preview-markdown`, so its 1.65 line height too.
            .line_height(relative(markdown::LINE_HEIGHT))
            .border_1()
            .border_color(tk.c(|t| t.divider))
            .rounded(tk.radius(8.))
            .bg(tk.c(|t| t.hover))
            .min_h(card)
            .flex()
            .flex_col()
            .children(properties.iter().enumerate().map(|(i, property)| {
                let value: AnyElement = match property {
                    Property::Scalar { value, .. } => div()
                        .min_w_0()
                        .text_color(tk.c(|t| t.text_primary))
                        .child(value.clone().test_text(value.clone()))
                        .into_any_element(),
                    Property::Sequence { values, .. } => div()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap(tk.px(4.))
                        .children(values.iter().map(|v| {
                            div()
                                .px(px(5. * z))
                                .py(px(z))
                                .rounded(tk.fixed_radius(9999.))
                                .bg(tk.c(|t| t.pressed))
                                .text_color(tk.c(|t| t.text_primary))
                                .child(v.clone().test_text(v.clone()))
                        }))
                        .into_any_element(),
                };
                div()
                    .id(("preview-property", i))
                    .test_support()
                    .aria_label(property.key().to_string())
                    .w_full()
                    .flex()
                    .when(stacked, |d| d.flex_col())
                    .when(!stacked, |d| d.gap(tk.px(8.)))
                    .flex_grow(1.)
                    .py(px(3. * z))
                    .when(i > 0, |d| d.border_t_1().border_color(tk.c(|t| t.divider)))
                    .child(
                        // `minmax(76px, 0.38fr) minmax(0, 1fr)`: the key
                        // takes 0.38 of the 1.38 shares, at least 76px.
                        div()
                            .id(("preview-property-key", i))
                            .test_support()
                            .min_w_0()
                            .when(!stacked, |d| {
                                d.flex_basis(px(0.))
                                    .flex_grow(0.38)
                                    .flex_shrink_0()
                                    .min_w(tk.px(76.))
                            })
                            .text_color(tk.c(|t| t.text_tertiary))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(property.key().to_string().test_text(property.key())),
                    )
                    .child(
                        div()
                            .id(("preview-property-value", i))
                            .test_support()
                            .min_w_0()
                            .when(!stacked, |d| d.flex_basis(px(0.)).flex_grow(1.))
                            .child(value),
                    )
            }));
        let width = self.markdown_width.clone();
        let scale = tk.scale.max(0.01);
        // The body's width. Whichever build is kept prepaints last, so its
        // width is the one recorded. Measured on the body, not the
        // scroller, whose full-size probe would overflow it.
        let view = view.on_prepaint(move |bounds, window, _| {
            let now = f32::from(bounds.size.width) / scale;
            if frontmatter::stacks(now) != frontmatter::stacks(width.replace(now)) {
                crate::ui::redraw_after_frame(window);
            }
        });
        div()
            .id("preview-document")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.text_scroll)
            .map(|d| Self::text_padding(d, gutter, tk))
            .text_size(tk.text_px(font))
            .child(panel)
            .child(view)
            .into_any_element()
    }

    fn render_document(
        &self,
        view: impl IntoElement,
        gutter: bool,
        font: f32,
        tk: &Tokens,
    ) -> AnyElement {
        div()
            .id("preview-document")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.text_scroll)
            .map(|d| Self::text_padding(d, gutter, tk))
            .text_size(tk.text_px(font))
            .child(view)
            .into_any_element()
    }

    fn render_folder(
        &self,
        children: &[preview::FolderChild],
        collapsed_root: Option<&str>,
        collapsed_note: Option<&str>,
        show_hidden: bool,
        tk: &Tokens,
    ) -> AnyElement {
        let rows: Vec<(String, bool)> = visible_children(children, show_hidden)
            .into_iter()
            .map(|c| (c.name.clone(), c.is_dir))
            .collect();
        if rows.is_empty() {
            return self.render_empty("No preview available", tk);
        }
        let tk_rows = *tk;
        let scroll = self.folder_scroll.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .py(tk.px(4.))
            .when_some(collapsed_root, |d, root| {
                d.child(
                    div()
                        .id("preview-collapsed-root")
                        .gtk_tooltip("Showing the contents of the only folder inside")
                        .test_support()
                        .aria_label(format!(
                            "{}/ {}",
                            wire::display(root),
                            collapsed_note.unwrap_or_default()
                        ))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(tk.px(6.))
                        .mx(tk.px(8.))
                        .mb(tk.px(6.))
                        .px(tk.px(8.))
                        .py(tk.px(5.))
                        .rounded(tk.fixed_radius(4.))
                        .border_1()
                        .border_color(tk.c(|t| t.divider))
                        .bg(tk.c(|t| t.hover))
                        .text_size(tk.text_px(12.))
                        .text_color(tk.c(|t| t.text_secondary))
                        .child(
                            Icon::new(IconName::Folder)
                                .with_size(tk.px(14.))
                                .text_color(tk.c(|t| t.accent)),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tk.c(|t| t.text_primary))
                                .whitespace_nowrap()
                                .child(format!("{}/", wire::display(root))),
                        )
                        .children(collapsed_note.map(|n| n.to_string())),
                )
            })
            // `VirtualList`'s `.virtual-viewport { overflow-y: auto }`: the
            // thin bar, and its 8px gutter while the rows overflow (this
            // frame's: the list sizes itself before it asks for rows).
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(crate::ui::scrollbar::with_vertical(
                        uniform_list("preview-folder-rows", rows.len(), move |range, _, cx| {
                            // The rows end at the gutter, as an `overflow: auto`
                            // box's content does beside its bar.
                            let width = scroll.0.borrow().last_item_size.and_then(|s| {
                                let gutter = tk_rows.px(tk_rows.scrollbar().gutter);
                                (s.contents.height > s.item.height).then(|| s.item.width - gutter)
                            });
                            range
                                .map(|i| {
                                    let (name, is_dir) = &rows[i];
                                    div()
                                        .id(("preview-folder-row", i))
                                        .test_support()
                                        .map(|d| match width {
                                            Some(w) => d.w(w),
                                            None => d.w_full(),
                                        })
                                        .h(px(FOLDER_ROW * tk_rows.scale))
                                        .flex()
                                        .items_center()
                                        .gap(tk_rows.px(8.))
                                        .px(tk_rows.px(16.))
                                        .text_size(tk_rows.text_px(13.))
                                        .map(|d| {
                                            if *is_dir {
                                                d.font_weight(FontWeight::MEDIUM)
                                                    .text_color(tk_rows.c(|t| t.text_primary))
                                            } else {
                                                d.text_color(tk_rows.c(|t| t.text_secondary))
                                            }
                                        })
                                        .child(entry_icon(
                                            &tk_rows, name, *is_dir, false, false, 16., cx,
                                        ))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                .child(wire::display(name)),
                                        )
                                })
                                .collect()
                        })
                        .item_pitch(px(0.), px(FOLDER_ROW * tk.scale))
                        .size_full()
                        .track_scroll(&self.folder_scroll),
                        "preview-folder-vbar",
                        &self.folder_scroll,
                        tk,
                    )),
            )
            .into_any_element()
    }

    fn render_image(
        &self,
        path: &str,
        pixels: Option<(u32, u32)>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Fullscreen zooms about the area's centre and pans (#236).
        let view = if self.fullscreen {
            self.zoom
        } else {
            ZoomView::default()
        };
        let docked_area = self.docked_area.clone();
        let measured_scale = self.image_scale.clone();
        let measured_center = self.image_center.clone();
        // `.preview-image-container`: 20px padding docked, none fullscreen.
        let fullscreen = self.fullscreen;
        let inset = if fullscreen { px(0.) } else { tk.px(20.) };
        // Natural size is in device-independent pixels at 100% zoom. The
        // fullscreen pane cancels the app zoom (`.preview-pane.fullscreen
        // { zoom: calc(1 / var(--app-zoom)) }`), so there a picture's
        // natural size, its pans and the checkerboard are unscaled.
        let scale = if fullscreen { 1.0 } else { tk.scale };
        let natural = pixels.map(|(pw, ph)| (pw as f32 * scale, ph as f32 * scale));
        let failed = (tk.c(|t| t.text_tertiary), tk.text_px(13.));
        let (backdrop_cursor, picture_cursor) =
            image_cursors(fullscreen, view.is_zoomed(), self.drag.is_some());
        let picture = img(picture::source(path))
            .object_fit(ObjectFit::Contain)
            // The header passed but the decode did not (a broken body, a
            // budget only the decode can see).
            .with_fallback(move || {
                div()
                    .id("preview-image-error")
                    .test_support()
                    .aria_label("Cannot preview image")
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(failed.1)
                    .text_color(failed.0)
                    .child("Cannot preview image")
                    .into_any_element()
            })
            .id("preview-image")
            .test_support()
            // `.preview-image`: `--radius-sm` and `--shadow-card` docked,
            // square fullscreen.
            .when(!fullscreen && tk.bevel.is_none(), |d| {
                d.rounded(tk.radius(crate::ui::settings::RADIUS_SM))
                    .shadow(vec![
                        BoxShadow {
                            color: hsla(0., 0., 0., 0.06),
                            offset: point(px(0.), tk.px(1.)),
                            blur_radius: tk.px(3.),
                            spread_radius: px(0.),
                            inset: false,
                        },
                        BoxShadow {
                            color: hsla(0., 0., 0., 0.04),
                            offset: point(px(0.), px(0.)),
                            blur_radius: tk.px(1.),
                            spread_radius: px(0.),
                            inset: false,
                        },
                    ])
            })
            .cursor(picture_cursor)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| {
                    if this.fullscreen && this.zoom.is_zoomed() {
                        this.drag = Some((e.position, false));
                    }
                }),
            )
            .on_click(cx.listener(|this, e: &ClickEvent, w, cx| {
                // A drag's release, or a click while zoomed, does not
                // toggle. One click toggles; the second of a double click
                // must not undo it.
                if std::mem::take(&mut this.drag_ended)
                    || (this.fullscreen && this.zoom.is_zoomed())
                {
                    cx.stop_propagation();
                    return;
                }
                if e.click_count() == 1 {
                    cx.stop_propagation();
                    let on = !this.fullscreen;
                    this.set_fullscreen(on, w, cx);
                }
            }));
        // The picture is sized from the area this frame lays out, never a
        // previous frame's (`fit.rs`): it hugs the visible picture, so only
        // the picture takes the click (#1078).
        let picture = fit::fit_to_bounds(move |area, window, _| {
            measured_scale.set(window.scale_factor());
            measured_center.set(area.center());
            if !fullscreen {
                docked_area.set(area.size);
            }
            let place = image_zoom::placement(
                natural,
                (f32::from(area.size.width), f32::from(area.size.height)),
                view,
                scale,
            );
            let origin = area.origin + point(px(place.x), px(place.y));
            let picture = picture.w(px(place.width)).h(px(place.height));
            (origin, picture.into_any_element())
        })
        .absolute()
        .size_full();
        // The checkerboard behind the picture (transparency shows through),
        // over the whole media area, padding included.
        let checker = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let s = tk_scale(scale);
                let fill: Hsla = gpui_kit::Rgba {
                    r: 1.,
                    g: 1.,
                    b: 1.,
                    a: 0.03,
                }
                .into();
                let (bw, bh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for [x, y, w, h] in preview::checker_squares(bw, bh, s) {
                        window.paint_quad(gpui_kit::fill(
                            Bounds::new(bounds.origin + point(px(x), px(y)), size(px(w), px(h))),
                            fill,
                        ));
                    }
                });
            },
        )
        .absolute()
        .size_full();
        div()
            .id("preview-checker")
            .test_support()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when_some(backdrop_cursor, |d, cursor| d.cursor(cursor))
            // Fullscreen, a clean click at fit zoom exits wherever it lands
            // (`use-preview-fullscreen.svelte.ts` `click`); the picture's
            // own click stops before this.
            .when(fullscreen, |d| {
                d.on_click(cx.listener(|this, e: &ClickEvent, w, cx| {
                    if std::mem::take(&mut this.drag_ended) || this.zoom.is_zoomed() {
                        return;
                    }
                    if e.click_count() == 1 {
                        cx.stop_propagation();
                        this.set_fullscreen(false, w, cx);
                    }
                }))
            })
            .child(checker)
            .child(
                div()
                    .id("preview-image-area")
                    .test_support()
                    .absolute()
                    .top(inset)
                    .left(inset)
                    .right(inset)
                    .bottom(inset)
                    .overflow_hidden()
                    .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                        // Ctrl+wheel zooms at the cursor (fullscreen only).
                        if !this.fullscreen || !e.modifiers.control {
                            return;
                        }
                        let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                        if dy == 0.0 {
                            return;
                        }
                        let c = this.image_center.get();
                        let anchor = image_zoom::Point::new(
                            f32::from(e.position.x - c.x) / scale,
                            f32::from(e.position.y - c.y) / scale,
                        );
                        let zoom = image_zoom::wheel_zoom(this.zoom.zoom, dy);
                        this.zoom = image_zoom::zoom_around(this.zoom, zoom, anchor);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                        let Some((last, moved)) = this.drag else {
                            return;
                        };
                        if e.pressed_button != Some(MouseButton::Left) {
                            this.drag = None;
                            return;
                        }
                        let delta = image_zoom::Point::new(
                            f32::from(e.position.x - last.x) / scale,
                            f32::from(e.position.y - last.y) / scale,
                        );
                        let moved = moved || image_zoom::exceeds_drag_slop(delta.x, delta.y);
                        this.zoom = image_zoom::pan_by(this.zoom, delta);
                        this.drag = Some((e.position, moved));
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, _| {
                            if let Some((_, moved)) = this.drag.take() {
                                this.drag_ended = moved;
                            }
                        }),
                    )
                    .child(picture),
            )
            .when(fullscreen, |d| d.child(zoom_pill(view.zoom)))
            .into_any_element()
    }

    /// The name a viewer's labels give the file.
    fn display_name(&self) -> String {
        self.subject()
            .map(|s| wire::display(&s.name))
            .unwrap_or_default()
    }

    /// Window pixels per CSS pixel of a viewer's chrome: it cancels the app
    /// zoom fullscreen, as the fullscreen pane does.
    fn viewer_unit(&self, tk: &Tokens) -> f32 {
        if self.fullscreen {
            1.0
        } else {
            tk.scale
        }
    }

    /// The PDF viewer for the content of this load generation, made on
    /// first draw.
    fn render_pdf(
        &mut self,
        path: &str,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let viewer = held(&self.pdf, self.generation).unwrap_or_else(|| {
            let (path, name) = (path.to_string(), self.display_name());
            let viewer = cx.new(|cx| pdf::PdfViewer::new(path, name, cx));
            let events =
                cx.subscribe_in(&viewer, window, |this, _, event, window, cx| match *event {
                    pdf::PdfEvent::ToggleFullscreen => {
                        let on = !this.fullscreen;
                        this.set_fullscreen(on, window, cx);
                    }
                    pdf::PdfEvent::StepSibling(delta) => cx.emit(PreviewEvent::StepSibling(delta)),
                });
            self.pdf = Some((self.generation, viewer.clone(), events));
            viewer
        });
        let (fullscreen, unit) = (self.fullscreen, self.viewer_unit(tk));
        viewer.update(cx, |v, _| {
            v.set_fullscreen(fullscreen);
            v.unit = unit;
        });
        viewer_box(viewer)
    }

    /// The video player for the content of this load generation, made on
    /// first draw.
    fn render_video(
        &mut self,
        path: &str,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let player = held(&self.video, self.generation).unwrap_or_else(|| {
            let (path, name) = (path.to_string(), self.display_name());
            let player = cx.new(|cx| video::VideoPlayer::new(path, name, window, cx));
            let events = cx.subscribe_in(&player, window, |this, player, event, window, cx| {
                match *event {
                    video::VideoEvent::ToggleFullscreen => {
                        let on = !this.fullscreen;
                        this.set_fullscreen(on, window, cx);
                        // At once: the second click of a double click reads it.
                        let on = this.fullscreen;
                        player.update(cx, |p, _| p.set_fullscreen(on));
                    }
                }
            });
            self.video = Some((self.generation, player.clone(), events));
            player
        });
        let (fullscreen, unit) = (self.fullscreen, self.viewer_unit(tk));
        player.update(cx, |p, _| {
            p.set_fullscreen(fullscreen);
            p.unit = unit;
        });
        viewer_box(player)
    }

    /// `PreviewCsvTable.svelte`: the header row (sticky, on the solid
    /// background over a divider, semibold) above the data rows, both on
    /// one column template (`CsvPreview::column_widths`); no stripes.
    /// Cells are `6px 10px` with 16px lines in the preview font, divided by
    /// a right border and a 65% bottom one. The table scrolls sideways as
    /// a whole; the rows scroll down under the header.
    fn render_csv(&self, table: &CsvPreview, font: f32, tk: &Tokens) -> AnyElement {
        let widths = table.column_widths();
        let total: f32 = widths.iter().sum();
        let row = |cells: &[String], height: f32, header: bool| {
            div()
                .flex()
                .flex_none()
                .w(tk.px(total))
                .h(tk.px(height))
                .children(cells.iter().enumerate().map(|(c, text)| {
                    div()
                        .id((if header { "csv-head-cell" } else { "csv-cell" }, c))
                        .test_support()
                        .flex_none()
                        .w(tk.px(widths.get(c).copied().unwrap_or(128.)))
                        .h_full()
                        .px(tk.px(10.))
                        .py(tk.px(6.))
                        .overflow_hidden()
                        .border_r_1()
                        .border_color(tk.c(|t| t.divider))
                        .when_some(tk.bevel.filter(|_| header), |d, b| {
                            d.border_0()
                                .shadow(bevel::edge(bevel::Edge::Raised, &b, tk))
                        })
                        .when(!header, |d| {
                            d.border_b_1()
                                .border_color(tk.c(|t| t.divider.mix_transparent(65.0)))
                        })
                        .children(text.split('\n').map(|line| {
                            div()
                                .h(tk.px(16.))
                                .whitespace_nowrap()
                                .child(line.to_string().test_text(line.to_string()))
                        }))
                }))
        };
        // `.preview-csv { overflow-x: auto }`: a table wider than the pane
        // ends above the bar's gutter (PIX-4(e)).
        let header = row(&table.header, preview::csv_row_height(&table.header), true)
            .id("csv-header")
            .test_support()
            .bg(tk.c(|t| t.background))
            .border_b_1()
            .border_color(tk.c(|t| t.divider))
            .when_some(tk.bevel, |d, b| {
                d.border_0().bg(crate::ui::theme::hsla(b.face))
            })
            .font_weight(FontWeight::SEMIBOLD);
        let gutter = tk.px(tk.scrollbar().gutter);
        let height = |cells: &[String]| tk.px(preview::csv_row_height(cells));
        let head = height(&table.header);
        // From the table's own size: what the scrollers last measured has the
        // bars' room in it, or is another file's.
        let tall = (table.rows.iter()).fold(head, |sum, cells| sum + height(cells));
        let view = self.csv_scroll.bounds().size;
        let (down, across) = match view.width > px(0.) {
            true => crate::ui::scrollbar::gutters(
                (f32::from(tk.px(total)), f32::from(tall)),
                (f32::from(view.width), f32::from(view.height)),
                f32::from(gutter),
            ),
            false => (false, false),
        };
        let foot = if across { gutter } else { px(0.) };
        let (square, corner) = crate::ui::scrollbar::corner(down && across, tk);
        let body = div()
            .id("preview-csv")
            .test_support()
            .size_full()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.csv_scroll)
            .pb(foot)
            .text_size(tk.text_px(font))
            .line_height(tk.px(16.))
            .text_color(tk.c(|t| t.text_secondary))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_full()
                    // The last column scrolls clear of the rows' bar.
                    .w(tk.px(total) + if down { gutter } else { px(0.) })
                    .h_full()
                    .child(header)
                    .child(
                        div()
                            .id("csv-rows")
                            .test_support()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.text_scroll)
                            .children(table.rows.iter().enumerate().map(|(i, cells)| {
                                row(cells, preview::csv_row_height(cells), false)
                                    .id(("csv-row", i))
                                    .test_support()
                            })),
                    ),
            );
        div()
            .relative()
            .size_full()
            .child(body)
            .child(div().absolute().inset_0().right(square).child(
                crate::ui::scrollbar::horizontal("csv-hbar", &self.csv_scroll, tk),
            ))
            .child(
                div()
                    .absolute()
                    .top(head)
                    .bottom(foot)
                    .left_0()
                    .right_0()
                    .child(crate::ui::scrollbar::vertical(
                        "csv-vbar",
                        &self.text_scroll,
                        tk,
                    )),
            )
            .child(corner)
            .into_any_element()
    }

    /// `el` as the content region's Tab stop (`role="region"
    /// tabindex="0"`): the keyboard scrolls `scroll` as the browser scrolls
    /// a focused scroller, its `:focus-visible` ring is inset on its box,
    /// and a press keeps the keyboard where it was (the list).
    fn region<E: InteractiveElement + ParentElement + Styled>(
        &self,
        el: E,
        scroll: &ScrollHandle,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> E {
        let ring =
            crate::ui::pane::FocusRing::focus_visible(&self.region_focus, window, cx).then(|| {
                div()
                    .id("preview-region-ring")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .border(tk.px(2.))
                    .border_color(tk.c(|t| t.focus_stroke))
            });
        let scroll = scroll.clone();
        el.track_focus(&self.region_focus)
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .on_key_down(cx.listener(move |_, e: &KeyDownEvent, _, cx| {
                let k = &e.keystroke;
                let page = f32::from(scroll.bounds().size.height);
                let max = f32::from(scroll.max_offset().y);
                let at = scroll.offset();
                let modified = k.modifiers.control || k.modifiers.alt || k.modifiers.platform;
                let to = (!modified)
                    .then(|| {
                        keyboard_scroll(&k.key, k.modifiers.shift, -f32::from(at.y), max, page)
                    })
                    .flatten();
                if let Some(y) = to {
                    cx.stop_propagation();
                    scroll.set_offset(point(at.x, px(-y)));
                    cx.notify();
                }
            }))
            .children(ring)
            .relative()
    }

    fn render_body(
        &mut self,
        settings: &Settings,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let font = settings.preview_font_size;
        let kind = self.subject().map(|s| s.kind());
        let fullscreen_text = self.fullscreen && kind.is_some_and(|k| k.is_text());
        // Fullscreen text zooms by the wheel on top of the app zoom (#1039):
        // `zoom` on the content scales its padding and reflow with it.
        let text_zoom = if fullscreen_text { self.zoom.zoom } else { 1.0 };
        let app_tk = tk;
        let tk = &Tokens {
            scale: tk.scale * text_zoom,
            ..*tk
        };
        let content = self.content().clone();
        let id = ElementId::from(SharedString::from(format!(
            "preview-doc-{}",
            self.generation
        )));
        if !matches!(content, PreviewContent::Html { .. }) {
            self.retire_document(window, cx);
        }
        if !matches!(content, PreviewContent::Pdf { .. }) {
            self.pdf = None;
        }
        if !matches!(content, PreviewContent::Video { .. }) {
            self.video = None;
        }
        let document = match &content {
            PreviewContent::Markdown { math, .. } => math.as_ref(),
            _ => None,
        };
        let math_body =
            math::Params::new(tk.px(font), window.scale_factor(), markdown::foreground(cx));
        self.show_math(document.map(|d| (d, math_body)), window, cx);
        // The Markdown view is built once a frame, for either layout.
        let markdown = match &content {
            PreviewContent::Markdown {
                math: Some(document),
                ..
            } => {
                let view =
                    markdown::view(id.clone(), document.source.clone(), font * text_zoom, cx);
                Some(Self::with_math(view, document, math_body, cx))
            }
            PreviewContent::Markdown { source, .. } => Some(markdown::view(
                id.clone(),
                source.clone(),
                font * text_zoom,
                cx,
            )),
            _ => None,
        };
        let body = match &content {
            PreviewContent::Empty => self.render_empty("Select a file to preview", tk),
            PreviewContent::Loading {
                held: Some((path, pixels)),
            } if !self.spinner => self.render_image(path, *pixels, tk, cx),
            // `.preview-loading`: the spinner centred with 24px padding,
            // once the load is slow enough to read. It stands alone: over
            // the previous image it read as that image loading (#2308).
            PreviewContent::Loading { .. } => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p(tk.px(24.))
                .when(self.spinner, |d| d.child(spinner(tk)))
                .into_any_element(),
            PreviewContent::Unsupported => self.render_empty("No preview available", tk),
            PreviewContent::Error(message) => div()
                .id("preview-error")
                .test_support()
                .aria_label(message.clone())
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p(tk.px(16.))
                .text_size(tk.text_px(13.))
                .text_color(tk.c(|t| t.critical))
                .child(message.clone())
                .into_any_element(),
            PreviewContent::Image { pixels, .. } => {
                let source = self.image_source().unwrap_or_default().to_string();
                self.render_image(&source, *pixels, tk, cx)
            }
            PreviewContent::Folder {
                children,
                collapsed_root,
                collapsed_note,
            } => self.render_folder(
                children,
                collapsed_root.as_deref(),
                *collapsed_note,
                settings.show_hidden,
                tk,
            ),
            PreviewContent::Csv { table } => self.render_csv(table, font, tk),
            PreviewContent::Markdown { .. }
            | PreviewContent::Text { .. }
            | PreviewContent::Code { .. } => {
                // Text scrolls under the shell's bar. Docked, it leaves the
                // gutter once it overflows (`overflow: auto`); fullscreen
                // keeps the bar over it (the wheel zooms) and no horizontal
                // one (`overflow-x: hidden`).
                let gutter =
                    !self.fullscreen && crate::ui::scrollbar::shows(&self.text_scroll, true);
                let body = match (&content, markdown) {
                    (PreviewContent::Markdown { properties, .. }, Some(view)) => {
                        self.render_markdown(properties, view, gutter, font, tk)
                    }
                    (PreviewContent::Text { text, .. }, _) => {
                        self.render_text(text, None, false, gutter, font, tk, cx)
                    }
                    (PreviewContent::Code { text, tokens, .. }, _) => {
                        self.render_text(text, tokens.as_deref(), true, gutter, font, tk, cx)
                    }
                    _ => Empty.into_any_element(),
                };
                crate::ui::scrollbar::with_vertical(
                    body,
                    "preview-text-vbar",
                    &self.text_scroll,
                    app_tk,
                )
            }
            PreviewContent::Html { source } => {
                let document = self.document(window, cx);
                let view = markdown::links(TextView::html(id, source.clone()))
                    .image_source(move |uri| picture::document_source(&document, uri))
                    .selectable(true)
                    .into_any_element();
                let path = self.subject().map(|s| s.path.clone());
                self.render_html(path, source, view, tk, window, cx)
            }
            PreviewContent::Pdf { path } => self.render_pdf(path, tk, window, cx),
            PreviewContent::Video { path } => self.render_video(path, tk, window, cx),
        };
        let truncated = content.truncated().map(|t| t.note());
        let is_video = kind == Some(PreviewKind::Video);
        let region = self.subject().map(|s| {
            format!(
                "Preview of {}{}",
                wire::display(&s.name),
                if is_video { " (video)" } else { "" }
            )
        });
        // `.video-preview-marker`: the video badge 8px inside the content's
        // top right; 52px down fullscreen, clear of the exit button. It
        // takes no pointer events (it has no listeners).
        let marker = is_video.then(|| {
            let (unit, top, right) = if self.fullscreen {
                (1.0, 52., 12.)
            } else {
                (tk.scale, 8. * tk.scale, 8. * tk.scale)
            };
            div()
                .absolute()
                .top(px(top))
                .right(px(right))
                .child(video::indicator("video-preview-marker", unit))
        });
        let enters_fullscreen = kind.is_none_or(|k| k.pane_fullscreenable());
        let content = div()
            .id("preview-content")
            .test_support()
            .when_some(region, |d, region| d.aria_label(region));
        self.region(content, &self.text_scroll, tk, window, cx)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                // A double click whose first click opened a link is the
                // link's (the WebView ignores one inside `a`): the text
                // view's second press starts a word selection, so only its
                // first reaches the link.
                let on_link = this.link_clicked.swap(false, Ordering::Relaxed);
                // Leaving is always allowed; a folder listing never enters (#2197).
                if e.click_count() == 2 && !on_link && (this.fullscreen || enters_fullscreen) {
                    let on = !this.fullscreen;
                    this.set_fullscreen(on, w, cx);
                }
            }))
            .child(div().flex_1().min_h_0().flex().child(body))
            .children(marker)
            .when_some(truncated, |d, note| {
                d.child(
                    div()
                        .id("preview-truncated")
                        .test_support()
                        .aria_label(note.clone())
                        .flex_none()
                        .px(tk.px(12.))
                        .py(tk.px(6.))
                        .text_size(tk.text_px(11.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .border_t_1()
                        .border_color(tk.c(|t| t.divider))
                        .child(note),
                )
            })
            .when(fullscreen_text, |d| {
                d.text_size(tk.text_px(font))
                    .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                        // Ctrl+wheel zooms the text; the plain wheel scrolls it
                        // (#2198), as do Up/Down.
                        let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                        if e.modifiers.control && dy != 0.0 {
                            let zoom = image_zoom::wheel_zoom(this.zoom.zoom, dy);
                            this.zoom = image_zoom::with_zoom(this.zoom, zoom);
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .child(zoom_pill(text_zoom))
            })
            .into_any_element()
    }
}

/// A viewer of one content (by load generation) and its events.
type Viewer<V> = Option<(u64, Entity<V>, Subscription)>;

/// The viewer `slot` holds for `generation`.
fn held<V>(slot: &Viewer<V>, generation: u64) -> Option<Entity<V>> {
    let (_, viewer, _) = slot.as_ref().filter(|(g, ..)| *g == generation)?;
    Some(viewer.clone())
}

/// `viewer` filling the preview's body.
fn viewer_box(viewer: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .child(viewer)
        .into_any_element()
}

/// `.fs-zoom-indicator` / `.fs-text-zoom-indicator`: a pill 16px above the
/// bottom edge, at 100% whatever the app zoom (the fullscreen pane cancels
/// it).
fn zoom_pill(zoom: f32) -> Div {
    div()
        .absolute()
        .bottom(px(16.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .id("preview-zoom-indicator")
                .test_support()
                .px(px(12.))
                .py(px(4.))
                .rounded_full()
                .bg(hsla(0., 0., 0., 0.55))
                .text_color(gpui_kit::white())
                .text_size(px(12.))
                .test_text(image_zoom::zoom_label(zoom))
                .child(image_zoom::zoom_label(zoom)),
        )
}

impl Render for PreviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::in_window(window, cx);
        let mono = crate::ui::theme::mono_stack(crate::ui::theme::MonoStack::System, cx);
        self.viewport = window.viewport_size();
        let position = dock_position(&AppState::get(cx).settings, window);
        // A gesture whose source changed under it (another dock edge, a
        // size set elsewhere) is dropped unsaved.
        self.resize
            .reconcile(&dock_source(&AppState::get(cx).settings, position));
        // A top or bottom dock lays a diff out as one row of chrome; its
        // floors follow the frame as last laid out (the dock's own size).
        let vertical = (position.is_vertical() && !self.fullscreen).then(|| {
            self.frame_bounds.get().unwrap_or(Bounds {
                origin: Point::default(),
                size: self.viewport,
            })
        });
        let inner = match self.render_diff(vertical, &tk, mono, window, cx) {
            Some(diff) => diff,
            None => self.render_file(window, cx).into_any_element(),
        };
        if self.fullscreen {
            // Fullscreen exposes no dock separator.
            return inner;
        }
        self.dock_frame(inner, position, window, cx)
    }
}

impl PreviewView {
    fn render_file(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.evict_images(window, cx);
        let tk = Tokens::in_window(window, cx);
        let settings = AppState::get(cx).settings.clone();
        let position = dock_position(&settings, window);
        let vertical = position.is_vertical() && !self.fullscreen;
        // Fullscreen hides the header and info rows so the content fills
        // the window (`.preview-pane.fullscreen .preview-header`).
        let show_info = settings.show_preview_info
            && (self.subject().is_some() || self.target().is_some())
            && !self.fullscreen;
        let row_limit = vertical.then(|| {
            let frame = self
                .frame_bounds
                .get()
                .map_or(self.viewport.width, |b| b.size.width);
            crate::domain::preview::vertical_header_limit(f32::from(frame) / tk.scale.max(0.01))
        });
        let header = show_info
            .then(|| self.render_header(row_limit, &tk))
            .flatten();
        let info = show_info.then(|| self.render_info(vertical, &tk));
        let sections = show_info
            .then(|| self.subject())
            .flatten()
            .map(|s| {
                AppState::get(cx)
                    .plugins
                    .registry
                    .preview_sections(&wire::display(&s.name), s.is_dir)
            })
            .filter(|sections| !sections.is_empty() || !self.plugin_info.is_empty())
            .map(|sections| self.render_sections(sections, &self.plugin_info, vertical, &tk, cx));
        let body = match self.target().and_then(|t| t.image_path.clone()) {
            Some(path) => self.render_image(&path, None, &tk, cx),
            None if self.target().is_some() => self.render_empty("No preview available", &tk),
            None => self.render_body(&settings, &tk, window, cx),
        };
        // Beside sections, a top or bottom dock's content keeps a floor of
        // min(96px, 40%) of the dock's preferred height.
        let body = if vertical && sections.is_some() {
            let dock = current_dock_size(self, &settings, position);
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(tk.px(CONTENT_FLOOR.min(dock * SECTIONS_SHARE)))
                .child(body)
                .into_any_element()
        } else {
            body
        };
        let root = div()
            .id("preview-pane")
            .test_support()
            .key_context(PREVIEW_FULLSCREEN)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .map(|d| {
                if self.fullscreen {
                    // `.preview-pane.fullscreen`: an opaque backdrop over the
                    // whole window.
                    d.bg(solid_background(&tk))
                } else {
                    // Docked, the layout's preview island paints the body's
                    // fill (`.preview-island`, `[data-region="preview-body"]`
                    // in `ui::workspace`), rounded: a fill here would square
                    // off the island's corners (GPUI cannot clip it).
                    d
                }
            })
            .on_key_down(cx.listener(Self::key_down));
        // `.fullscreen-exit` is a `<button>` before the content in the
        // page's order: its stop is painted first, the button last.
        let (exit_stop, exit) = self
            .fullscreen
            .then(|| {
                let stop = keyed::Stop {
                    id: "preview-fullscreen-exit".into(),
                    radius: px(crate::ui::settings::RADIUS_SM),
                    keys: keyed::Keys::Button,
                    click: true,
                };
                let press = keyed::press(cx, |this, w, cx| this.set_fullscreen(false, w, cx));
                let unzoomed = Tokens { scale: 1., ..tk };
                // `.fullscreen-exit`: 28px, 12px from the corner, the
                // subtle fill and control stroke. The fullscreen pane
                // cancels the app zoom (`zoom: calc(1 / --app-zoom)`),
                // so its chrome, ring included, is in unscaled pixels.
                let button = div()
                    .id("preview-fullscreen-exit")
                    .test_support()
                    .absolute()
                    .top(px(12.))
                    .right(px(12.))
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(tk.fixed_radius(crate::ui::settings::RADIUS_SM))
                    .border_1()
                    .border_color(tk.c(|t| t.control_stroke))
                    .cursor_pointer()
                    .text_color(tk.c(|t| t.text_secondary))
                    .bg(tk.c(|t| t.hover))
                    .gtk_tooltip(match self.modal {
                        true => "Close (Esc)",
                        false => "Exit full screen (Esc)",
                    })
                    .map(|d| bevel::push(d, true, false, &unzoomed))
                    .child(match &tk.bevel {
                        Some(b) => bevel::glyph("close", b, &unzoomed),
                        None => Icon::new(IconName::X).with_size(px(14.)).into_any_element(),
                    });
                let early = div().id("preview-fullscreen-exit-stop").absolute().size_0();
                keyed::control_split(early, button, stop, press, &unzoomed, window, cx)
            })
            .unzip();
        let root = root.children(exit_stop);
        let root = if vertical {
            // A wide, short dock: name, badge and metadata share one row so
            // the content keeps the height.
            root.child(
                div()
                    .flex()
                    .flex_none()
                    .w_full()
                    .children(header)
                    .children(info),
            )
            .children(sections)
            .child(body)
        } else {
            root.children(header)
                .child(body)
                .children(info)
                .children(sections)
        };
        if self.fullscreen {
            return root.children(exit).into_any_element();
        }
        // The body's divider on its docked edge; a layout may drop it
        // (Floating Islands: the island's own border bounds it).
        let lt = crate::ui::layout::tokens(window, cx);
        let rule = lt.preview_rule;
        root.when_some(rule, |d, rule| {
            d.border_color(crate::ui::theme::hsla(rule))
                .map(|d| match position {
                    DockPosition::Right => d.border_l_1(),
                    DockPosition::Bottom => d.border_t_1(),
                    DockPosition::Top => d.border_b_1(),
                })
        })
        .into_any_element()
    }

    /// The docked pane with its resize separator (`.preview-dock >
    /// .resize-handle`, `ResizeHandle.svelte`): a drag follows the pointer
    /// in design pixels and is saved once when it ends; with focus, the
    /// dock's arrows step 10px and Home/End jump to the bounds. The
    /// separator sits on the dock, so a diff resizes like a file.
    fn dock_frame(
        &mut self,
        inner: AnyElement,
        position: DockPosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tk = Tokens::in_window(window, cx);
        let lt = crate::ui::layout::tokens(window, cx);
        let (axis, edge) = match position {
            DockPosition::Right => (Axis::Horizontal, HandleEdge::Leading),
            DockPosition::Bottom => (Axis::Vertical, HandleEdge::Leading),
            DockPosition::Top => (Axis::Vertical, HandleEdge::Trailing),
        };
        let on_axis = move |p: Point<Pixels>| -> f32 {
            f32::from(match position {
                DockPosition::Right => p.x,
                DockPosition::Bottom | DockPosition::Top => p.y,
            })
        };
        let frame_bounds = self.frame_bounds.clone();
        // A bottom dock's separator is on the same edge.
        let below = match position {
            DockPosition::Bottom => crate::ui::layout::RESIZE_HIT - lt.resize.outward,
            DockPosition::Right | DockPosition::Top => 0.0,
        };
        let move_handle = self.move_handle(tk.px(below.max(2.0)), &tk);
        div()
            .id("preview-frame")
            .group(FRAME_GROUP)
            .size_full()
            .relative()
            .on_prepaint(move |b, _, _| frame_bounds.set(Some(b)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_empty))
            .child(self.pull_listeners(cx))
            // The separator's Tab stop, ahead of the content's as the
            // page's handle is (`PreviewPane.svelte`); the handle itself is
            // drawn after the content, over its edge.
            .child(
                div()
                    .id("preview-resize-stop")
                    .absolute()
                    .size_0()
                    .track_focus(&self.resize_focus)
                    .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                        let m = &e.keystroke.modifiers;
                        if m.control || m.alt || m.platform {
                            return;
                        }
                        let Some(key) = DockKey::from_key(&e.keystroke.key) else {
                            return;
                        };
                        let source = dock_source(&AppState::get(cx).settings, position);
                        let Some(commits) = this.resize.key(key, &source) else {
                            return;
                        };
                        this.resize_viewport = None;
                        for commit in commits {
                            save_dock_size(commit, cx);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .child(inner)
            .children(move_handle)
            .child(
                resize_handle::<PreviewResize, EmptyDrag>("preview-resize", axis)
                    .inside(edge)
                    .with_appearance(crate::ui::layout::edge_handle(
                        &lt.resize,
                        &tk,
                        crate::ui::pane::FocusRing::focus_visible(&self.resize_focus, window, cx),
                        self.resize_hover.lit(),
                    ))
                    .on_hover(cx.listener(|this, over: &bool, _, cx| {
                        this.resize_hover.set(*over, |p| &mut p.resize_hover, cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                            // The separator's own press: never the pane's
                            // double-click fullscreen gesture, and it leaves
                            // the keyboard where it was (`startResize`
                            // prevents the pointerdown's default, so the
                            // browser does not focus the separator).
                            cx.stop_propagation();
                            window.prevent_default();
                            if e.click_count > 1 {
                                return;
                            }
                            let scale = Tokens::get(cx).scale;
                            let rendered = this.frame_bounds.get().map(|b| {
                                f32::from(match position {
                                    DockPosition::Right => b.size.width,
                                    _ => b.size.height,
                                }) / scale
                            });
                            let source = dock_source(&AppState::get(cx).settings, position);
                            this.resize_viewport = Some(window.viewport_size());
                            if let Some(commit) =
                                this.resize
                                    .start(on_axis(e.position), scale, rendered, &source)
                            {
                                save_dock_size(commit, cx);
                            }
                            cx.notify();
                        }),
                    )
                    .on_drag(PreviewResize, |_, _, _, cx| cx.new(|_| EmptyDrag)),
            )
            .on_drag_move::<PreviewResize>(cx.listener(
                move |this, e: &DragMoveEvent<PreviewResize>, _, cx| {
                    // The button is no longer held: its release was missed
                    // (`use-resize-owner` `move`), so the drag ends here.
                    if e.event.pressed_button != Some(MouseButton::Left) {
                        this.end_resize(cx);
                        return;
                    }
                    let source = dock_source(&AppState::get(cx).settings, position);
                    this.resize.drag(on_axis(e.event.position), &source);
                    cx.notify();
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_resize(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_resize(cx)),
            )
            .into_any_element()
    }

    /// `view` noting when a click opened one of its links, so the pane's
    /// double-click gesture can leave the link's double click alone.
    fn remember_link_clicks(&self, view: TextView) -> TextView {
        let clicked = self.link_clicked.clone();
        view.on_link_click(move |url, click, _, cx| {
            clicked.store(true, Ordering::Relaxed);
            markdown::open_link(url, click, cx);
        })
    }

    /// The HTML document of this load, its pictures sharing one budget; a
    /// new load's document retires the last.
    fn document(&mut self, window: &mut Window, cx: &mut App) -> Arc<picture::Document> {
        match &self.document {
            Some((generation, document)) if *generation == self.generation => document.clone(),
            _ => {
                self.retire_document(window, cx);
                let document = picture::Document::new();
                self.document = Some((self.generation, document.clone()));
                document
            }
        }
    }

    fn retire_document(&mut self, window: &mut Window, cx: &mut App) {
        if let Some((_, document)) = self.document.take() {
            picture::evict_document(&document, window, cx);
        }
    }

    /// The pictures the HTML document shown has decoded (or tried to).
    pub fn document_pictures(&self) -> Vec<picture::DocumentImage> {
        self.document
            .as_ref()
            .map(|(_, document)| document.pictures())
            .unwrap_or_default()
    }

    /// Counts each remembered picture as what its decode produced, once
    /// done, evicting past the cache's bounds what the pane no longer
    /// draws.
    fn measure_images(&mut self, cx: &mut App) {
        let gone = {
            let sizes = AppState::get(cx).decoded.lock_or_recover();
            self.images.measure(|source| sizes.pixels(source))
        };
        self.forget_undrawn(gone, cx);
    }

    /// Drops the pictures let go of from the GPU atlas.
    pub fn evict_images(&mut self, window: &mut Window, cx: &mut App) {
        self.measure_images(cx);
        self.retired.drop_now(window, cx);
    }
}

/// `.spinner`: 20px, in the accent (`PreviewPane.svelte`).
fn spinner(tk: &Tokens) -> impl IntoElement {
    crate::ui::spinner::spinner("preview-loading", crate::ui::spinner::Size::Preview, tk)
}

/// The image surface's cursors (`PreviewImageSurface.svelte:75-116`):
/// the backdrop's (none docked, where it is the pane's) and the picture's.
/// Docked, the picture zooms in (opens fullscreen); fullscreen, the
/// backdrop zooms out (exits) and the picture zooms in at fit, is grabbed
/// zoomed and grabbing, with the backdrop, while panned.
fn image_cursors(
    fullscreen: bool,
    zoomed: bool,
    panning: bool,
) -> (Option<CursorStyle>, CursorStyle) {
    match (fullscreen, zoomed, panning) {
        (false, ..) => (None, CursorStyle::ZoomIn),
        (true, _, true) => (Some(CursorStyle::ClosedHand), CursorStyle::ClosedHand),
        (true, true, false) => (Some(CursorStyle::ZoomOut), CursorStyle::OpenHand),
        (true, false, false) => (Some(CursorStyle::ZoomOut), CursorStyle::ZoomIn),
    }
}

/// The version a remembered picture is keyed by.
fn image_version(subject: &PreviewSubject) -> preview_image_cache::Version {
    (subject.size, subject.mtime_secs, subject.mtime_nanos)
}

/// The resize source for `position`: its spec and the raw stored size of
/// the setting it resizes.
pub fn dock_source(settings: &Settings, position: DockPosition) -> Source {
    let spec = dock_resize::spec(position);
    let stored = spec.target.read(settings);
    Source { spec, stored }
}

/// Saves a dock size a gesture or key committed.
fn save_dock_size(commit: Commit, cx: &mut App) {
    AppState::update_settings(cx, |s| commit.target.write(s, commit.value));
}

/// The docked size for the current settings and any drag in progress.
pub fn current_dock_size(
    preview: &PreviewView,
    settings: &Settings,
    position: DockPosition,
) -> f32 {
    preview.resize.value(&dock_source(settings, position))
}

#[cfg(test)]
mod cursor_tests {
    use super::image_cursors;
    use gpui_kit::CursorStyle::{ClosedHand, OpenHand, ZoomIn, ZoomOut};

    /// AUD-6b (`PreviewImageSurface.svelte:82,97,103,106,115`).
    #[test]
    fn the_picture_zooms_in_and_the_fullscreen_backdrop_zooms_out() {
        assert_eq!(image_cursors(false, false, false), (None, ZoomIn), "docked");
        assert_eq!(
            image_cursors(true, false, false),
            (Some(ZoomOut), ZoomIn),
            "fit"
        );
        assert_eq!(
            image_cursors(true, true, false),
            (Some(ZoomOut), OpenHand),
            "zoomed"
        );
        assert_eq!(
            image_cursors(true, true, true),
            (Some(ClosedHand), ClosedHand),
            "panning"
        );
    }
}
