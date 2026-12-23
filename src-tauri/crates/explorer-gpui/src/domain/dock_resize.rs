//! The preview dock's resize gesture (`state/scalar-resize.ts` over
//! `domain/preview-size.ts` and `domain/resize-size.ts`): one pure state
//! machine for the pointer drag and the separator's keys.
//!
//! A draft belongs to one captured gesture. It follows the pointer in design
//! pixels (the pointer's travel over the zoom) and is saved once, when the
//! gesture ends; ordinary interruptions (window blur, a window resize, a zoom
//! change, fullscreen, hiding the preview) end it the same way, saving what
//! was published. A change of the source itself (the dock moves to another
//! edge, or the stored size changes from elsewhere) supersedes the draft: it
//! is dropped and the source wins. The separator's keys commit at once.
//!
//! Sizes are design pixels. A stored zero means the dock's default
//! (`zeroIsDefault`); a gesture never writes zero.

use crate::domain::preview::DockPosition;
use crate::domain::settings::{
    clamp_terminal_height, Settings, TERMINAL_HEIGHT_DEFAULT, TERMINAL_HEIGHT_RANGE,
};

/// The setting a dock size lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// `previewPaneWidth` (the right dock).
    Width,
    /// `previewPaneHeight` (top and bottom docks).
    Height,
    /// `terminalPanelHeight` (the terminal, docked under the panes).
    TerminalHeight,
}

impl Target {
    /// The raw stored size.
    pub fn read(self, s: &Settings) -> f32 {
        match self {
            Target::Width => s.preview_pane_width,
            Target::Height => s.preview_pane_height,
            Target::TerminalHeight => s.terminal_panel_height,
        }
    }

    /// Saves a committed size (the terminal keeps whole pixels,
    /// `setTerminalPanelHeight`).
    pub fn write(self, s: &mut Settings, value: f32) {
        match self {
            Target::Width => s.preview_pane_width = value,
            Target::Height => s.preview_pane_height = value,
            Target::TerminalHeight => s.terminal_panel_height = clamp_terminal_height(value),
        }
    }

    fn vertical(self) -> bool {
        !matches!(self, Target::Width)
    }
}

/// One dock edge's size bounds and drag direction (`previewResizeSpec`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockSpec {
    pub target: Target,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    /// The handle grows the dock when moved in the negative direction
    /// (left for a right dock, up for a bottom dock).
    pub invert: bool,
    /// Whole pixels, the draft included (`integer` in `boundSize`).
    pub integer: bool,
}

/// `NUMERIC_SETTINGS.previewPaneWidth` with the 280px default.
const WIDTH: (f32, f32, f32) = (160.0, 600.0, 280.0);
/// `NUMERIC_SETTINGS.previewPaneHeight` with the 240px default.
const HEIGHT: (f32, f32, f32) = (120.0, 600.0, 240.0);

/// One arrow key's step (`resizeSizeFromKey`).
pub const KEY_STEP: f32 = 10.0;

/// The terminal's top edge (`TerminalPanel.svelte`'s `useControlledSize`:
/// `terminalPanelHeight` 96-800, default 240, the y axis inverted: up
/// grows it).
pub const TERMINAL: DockSpec = DockSpec {
    target: Target::TerminalHeight,
    min: TERMINAL_HEIGHT_RANGE.0,
    max: TERMINAL_HEIGHT_RANGE.1,
    default: TERMINAL_HEIGHT_DEFAULT,
    invert: true,
    integer: true,
};

/// The terminal's resize source as the settings read now.
pub fn terminal_source(settings: &Settings) -> Source {
    Source {
        spec: TERMINAL,
        stored: settings.terminal_panel_height,
    }
}

/// The spec for a resolved dock edge.
pub fn spec(position: DockPosition) -> DockSpec {
    let ((min, max, default), target, invert) = match position {
        DockPosition::Right => (WIDTH, Target::Width, true),
        DockPosition::Bottom => (HEIGHT, Target::Height, true),
        DockPosition::Top => (HEIGHT, Target::Height, false),
    };
    DockSpec {
        target,
        min,
        max,
        default,
        invert,
        integer: false,
    }
}

/// A separator key (`resizeSizeFromKey`). Which arrows act depends on the
/// dock's axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockKey {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

impl DockKey {
    /// GPUI's key name, or `None` for a key the separator leaves alone.
    pub fn from_key(key: &str) -> Option<DockKey> {
        Some(match key {
            "left" => DockKey::Left,
            "right" => DockKey::Right,
            "up" => DockKey::Up,
            "down" => DockKey::Down,
            "home" => DockKey::Home,
            "end" => DockKey::End,
            _ => return None,
        })
    }
}

impl DockSpec {
    fn bound(&self, value: f32) -> f32 {
        let value = if self.integer { value.round() } else { value };
        value.clamp(self.min, self.max)
    }

    /// The size a stored value shows: zero or a junk value is the default
    /// (`clampResizeSize` with `zeroIsDefault`).
    pub fn resolve(&self, stored: f32) -> f32 {
        self.bound(if stored.is_finite() && stored != 0.0 {
            stored
        } else {
            self.default
        })
    }

    /// `initial` plus the pointer's travel `delta` (window pixels) over
    /// `scale` (`draggedResizeSize`). A junk delta or scale keeps `initial`.
    pub fn dragged(&self, initial: f32, delta: f32, scale: f32) -> f32 {
        if !delta.is_finite() || !scale.is_finite() || scale <= 0.0 {
            return initial;
        }
        let sign = if self.invert { -1.0 } else { 1.0 };
        self.bound(initial + delta / scale * sign)
    }

    /// The size after a separator key, or `None` for a key this axis
    /// ignores: Home and End jump to the bounds, the axis' arrows step.
    pub fn after_key(&self, value: f32, key: DockKey) -> Option<f32> {
        let (negative, positive) = if self.target.vertical() {
            (DockKey::Up, DockKey::Down)
        } else {
            (DockKey::Left, DockKey::Right)
        };
        let sign = if self.invert { -1.0 } else { 1.0 };
        match key {
            DockKey::Home => Some(self.min),
            DockKey::End => Some(self.max),
            k if k == positive => Some(self.bound(value + KEY_STEP * sign)),
            k if k == negative => Some(self.bound(value - KEY_STEP * sign)),
            _ => None,
        }
    }
}

/// The source as it is now: the resolved dock's spec and the raw stored
/// value of its target setting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Source {
    pub spec: DockSpec,
    pub stored: f32,
}

/// A size to save into `target`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Commit {
    pub target: Target,
    pub value: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Gesture {
    /// The raw stored value and spec when the gesture began.
    source: f32,
    spec: DockSpec,
    initial: f32,
    value: f32,
    /// Where the pointer was pressed (window pixels on the dock's axis).
    client: f32,
    scale: f32,
    /// The draft moved away from where it started: only then is it saved.
    adjusted: bool,
}

impl Gesture {
    /// The source changed under the gesture: another dock edge, or another
    /// stored value (compared bit for bit, as `Object.is`).
    fn superseded(&self, now: &Source) -> bool {
        self.spec != now.spec || self.source.to_bits() != now.stored.to_bits()
    }
}

/// The dock's resize state: at most one gesture.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DockResize {
    gesture: Option<Gesture>,
}

impl DockResize {
    /// The size to lay out: a live draft, else the source's.
    pub fn value(&self, now: &Source) -> f32 {
        match &self.gesture {
            Some(g) if !g.superseded(now) => g.value,
            _ => now.spec.resolve(now.stored),
        }
    }

    /// A gesture owns the dock (a live, not superseded draft).
    pub fn is_resizing(&self, now: &Source) -> bool {
        self.gesture.as_ref().is_some_and(|g| !g.superseded(now))
    }

    /// A press on the handle at `client` (window pixels on the dock's axis)
    /// with `scale` window pixels per design pixel. `rendered` is the dock's
    /// size on screen when layout has shrunk it below its preference
    /// (#2005, a vertical dock in a short window): the gesture starts there,
    /// so the edge follows the pointer with no dead zone. Returns what an
    /// earlier gesture, ended by this press, saves.
    pub fn start(
        &mut self,
        client: f32,
        scale: f32,
        rendered: Option<f32>,
        now: &Source,
    ) -> Option<Commit> {
        let ended = self.end(now);
        if !client.is_finite() || !scale.is_finite() || scale <= 0.0 {
            return ended;
        }
        let source = match ended {
            Some(c) if c.target == now.spec.target => c.value,
            _ => now.stored,
        };
        let preferred = now.spec.resolve(source);
        let initial = match rendered {
            Some(r) if r.is_finite() && r >= 0.0 && r < preferred => now.spec.bound(r),
            _ => preferred,
        };
        self.gesture = Some(Gesture {
            source,
            spec: now.spec,
            initial,
            value: initial,
            client,
            scale,
            adjusted: false,
        });
        ended
    }

    /// The pointer moved to `client`. A superseded gesture is dropped.
    pub fn drag(&mut self, client: f32, now: &Source) {
        self.reconcile(now);
        let Some(g) = self.gesture.as_mut() else {
            return;
        };
        if !client.is_finite() {
            return;
        }
        let next = g.spec.dragged(g.initial, client - g.client, g.scale);
        g.adjusted |= next != g.value;
        g.value = next;
    }

    /// The gesture ends (release, blur, window resize, zoom, fullscreen,
    /// the preview hidden): a moved, not superseded draft is saved.
    pub fn end(&mut self, now: &Source) -> Option<Commit> {
        let g = self.gesture.take()?;
        (g.adjusted && !g.superseded(now)).then_some(Commit {
            target: g.spec.target,
            value: g.value,
        })
    }

    /// Drops any gesture without saving it.
    pub fn discard(&mut self) {
        self.gesture = None;
    }

    /// Drops a gesture whose source changed under it.
    pub fn reconcile(&mut self, now: &Source) {
        if self.gesture.as_ref().is_some_and(|g| g.superseded(now)) {
            self.gesture = None;
        }
    }

    /// A separator key. `None`: not the separator's key, let it through.
    /// Otherwise the commits to apply in order (an interrupted drag's
    /// draft, then the step from it); empty when the key changed nothing.
    pub fn key(&mut self, key: DockKey, now: &Source) -> Option<Vec<Commit>> {
        self.reconcile(now);
        now.spec.after_key(self.value(now), key)?;
        let mut commits: Vec<Commit> = self.end(now).into_iter().collect();
        let stored = match commits.first() {
            Some(c) if c.target == now.spec.target => c.value,
            _ => now.stored,
        };
        let previous = now.spec.resolve(stored);
        if let Some(next) = now.spec.after_key(previous, key) {
            if next != previous {
                commits.push(Commit {
                    target: now.spec.target,
                    value: next,
                });
            }
        }
        Some(commits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn right(stored: f32) -> Source {
        Source {
            spec: spec(DockPosition::Right),
            stored,
        }
    }

    fn top(stored: f32) -> Source {
        Source {
            spec: spec(DockPosition::Top),
            stored,
        }
    }

    fn bottom(stored: f32) -> Source {
        Source {
            spec: spec(DockPosition::Bottom),
            stored,
        }
    }

    /// TM review L3: the terminal's draft is whole pixels while it is
    /// dragged, not only once saved (`useControlledSize`'s `integer: true`,
    /// `boundSize`); the preview's stays fractional (#975).
    #[test]
    fn the_terminal_draft_rounds_to_whole_pixels() {
        let now = Source {
            spec: TERMINAL,
            stored: 240.0,
        };
        let mut r = DockResize::default();
        r.start(500.0, 1.5, None, &now);
        // Up 10 window px at 150%: 6.67 design px taller.
        r.drag(490.0, &now);
        assert_eq!(r.value(&now), 247.0);
        r.drag(489.0, &now);
        assert_eq!(r.value(&now), 247.0);
        assert_eq!(r.end(&now).map(|c| c.value), Some(247.0));
        assert_eq!(TERMINAL.resolve(240.4), 240.0);
        let mut p = DockResize::default();
        let preview = bottom(240.0);
        p.start(500.0, 1.5, None, &preview);
        p.drag(490.0, &preview);
        assert!((p.value(&preview) - (240.0 + 10.0 / 1.5)).abs() < 1e-3);
    }

    #[test]
    fn zero_and_junk_resolve_to_the_default_and_values_clamp() {
        let s = spec(DockPosition::Right);
        assert_eq!(s.resolve(0.0), 280.0);
        assert_eq!(s.resolve(f32::NAN), 280.0);
        assert_eq!(s.resolve(5.0), 160.0);
        assert_eq!(s.resolve(9000.0), 600.0);
        assert_eq!(spec(DockPosition::Bottom).resolve(0.0), 240.0);
        assert_eq!(spec(DockPosition::Top).resolve(50.0), 120.0);
    }

    #[test]
    fn a_drag_follows_the_pointer_in_design_pixels_and_commits_once() {
        for (zoom, scale) in [(80, 0.8_f32), (150, 1.5)] {
            let mut r = DockResize::default();
            let now = right(0.0);
            assert_eq!(r.start(1000.0, scale, None, &now), None);
            r.drag(1000.0 - 30.0, &now);
            assert!(
                (r.value(&now) - (280.0 + 30.0 / scale)).abs() < 1e-3,
                "{zoom}%"
            );
            r.drag(1000.0 - 60.0, &now);
            let expected = 280.0 + 60.0 / scale;
            assert!((r.value(&now) - expected).abs() < 1e-3, "{zoom}%");
            let commit = r.end(&now).expect("a moved draft is saved");
            assert_eq!(commit.target, Target::Width);
            assert!((commit.value - expected).abs() < 1e-3);
            assert_eq!(r.end(&now), None, "saved once");
        }
    }

    #[test]
    fn top_and_bottom_drags_grow_toward_the_list() {
        let mut r = DockResize::default();
        let now = top(0.0);
        r.start(100.0, 1.0, None, &now);
        r.drag(130.0, &now);
        assert_eq!(r.value(&now), 270.0, "a top dock grows downward");
        let mut r = DockResize::default();
        let now = bottom(0.0);
        r.start(500.0, 1.0, None, &now);
        r.drag(470.0, &now);
        assert_eq!(r.value(&now), 270.0, "a bottom dock grows upward");
    }

    #[test]
    fn a_press_without_movement_saves_nothing() {
        let mut r = DockResize::default();
        let now = right(0.0);
        r.start(10.0, 1.0, None, &now);
        assert_eq!(r.end(&now), None);
        // A drag back to the start is still a move that was published.
        r.start(10.0, 1.0, None, &now);
        r.drag(0.0, &now);
        r.drag(10.0, &now);
        assert_eq!(
            r.end(&now),
            Some(Commit {
                target: Target::Width,
                value: 280.0
            })
        );
    }

    #[test]
    fn an_interruption_saves_the_published_draft() {
        // Blur, a window resize or fullscreen end the gesture like a release.
        let mut r = DockResize::default();
        let now = top(0.0);
        r.start(100.0, 1.0, None, &now);
        r.drag(130.0, &now);
        assert_eq!(r.end(&now).map(|c| c.value), Some(270.0));
        // Later input of that pointer changes nothing.
        r.drag(160.0, &now);
        assert_eq!(r.value(&now), 240.0);
        assert_eq!(r.end(&now), None);
    }

    #[test]
    fn switching_the_dock_edge_discards_the_draft() {
        // top → bottom: the same setting, another direction.
        let mut r = DockResize::default();
        r.start(100.0, 1.0, None, &top(0.0));
        r.drag(130.0, &top(0.0));
        assert_eq!(
            r.value(&bottom(0.0)),
            240.0,
            "the new edge shows its source"
        );
        r.drag(180.0, &bottom(0.0));
        assert_eq!(r.end(&bottom(0.0)), None, "nothing is saved");
        // right → bottom: another setting.
        let mut r = DockResize::default();
        r.start(1000.0, 1.0, None, &right(0.0));
        r.drag(970.0, &right(0.0));
        assert!(!r.is_resizing(&bottom(0.0)));
        assert_eq!(r.end(&bottom(0.0)), None);
    }

    #[test]
    fn an_external_change_of_the_stored_size_wins() {
        for (initial, external) in [(280.0, 0.0), (0.0, 280.0)] {
            let mut r = DockResize::default();
            r.start(1000.0, 1.0, None, &right(initial));
            r.drag(970.0, &right(initial));
            assert_eq!(r.value(&right(initial)), 310.0);
            assert_eq!(r.value(&right(external)), 280.0);
            r.drag(920.0, &right(external));
            assert_eq!(r.end(&right(external)), None, "{initial} → {external}");
        }
    }

    #[test]
    fn a_shrunk_dock_starts_from_its_rendered_size() {
        let mut r = DockResize::default();
        let now = bottom(600.0);
        r.start(500.0, 1.0, Some(380.0), &now);
        assert_eq!(r.value(&now), 380.0, "no dead zone");
        r.drag(490.0, &now);
        assert_eq!(r.value(&now), 390.0);
        // A rendered size at or above the preference is the preference.
        let mut r = DockResize::default();
        r.start(500.0, 1.0, Some(700.0), &now);
        assert_eq!(r.value(&now), 600.0);
        // Junk rendered sizes are ignored.
        let mut r = DockResize::default();
        r.start(500.0, 1.0, Some(f32::NAN), &now);
        assert_eq!(r.value(&now), 600.0);
    }

    #[test]
    fn junk_input_starts_no_gesture_and_moves_nothing() {
        let mut r = DockResize::default();
        let now = right(0.0);
        r.start(f32::NAN, 1.0, None, &now);
        assert!(!r.is_resizing(&now));
        r.start(10.0, 0.0, None, &now);
        assert!(!r.is_resizing(&now));
        r.start(10.0, 1.0, None, &now);
        r.drag(f32::INFINITY, &now);
        assert_eq!(r.value(&now), 280.0);
        r.drag(-1e9, &now);
        assert_eq!(r.value(&now), 600.0, "clamped");
    }

    #[test]
    fn keys_step_along_the_docks_axis_and_jump_to_the_bounds() {
        let mut r = DockResize::default();
        let one = |value| {
            Some(vec![Commit {
                target: Target::Width,
                value,
            }])
        };
        assert_eq!(r.key(DockKey::Left, &right(0.0)), one(290.0));
        assert_eq!(r.key(DockKey::Right, &right(0.0)), one(270.0));
        assert_eq!(r.key(DockKey::Home, &right(0.0)), one(160.0));
        assert_eq!(r.key(DockKey::End, &right(0.0)), one(600.0));
        assert_eq!(r.key(DockKey::Up, &right(0.0)), None, "not this axis");
        assert_eq!(
            r.key(DockKey::End, &right(600.0)),
            Some(vec![]),
            "at the bound"
        );
        let height = |value| {
            Some(vec![Commit {
                target: Target::Height,
                value,
            }])
        };
        assert_eq!(r.key(DockKey::Down, &top(0.0)), height(250.0));
        assert_eq!(r.key(DockKey::Up, &bottom(0.0)), height(250.0));
        assert_eq!(r.key(DockKey::Up, &top(0.0)), height(230.0));
        assert_eq!(r.key(DockKey::Left, &bottom(0.0)), None);
        assert_eq!(r.key(DockKey::Home, &bottom(0.0)), height(120.0));
        assert_eq!(DockKey::from_key("pageup"), None);
    }

    #[test]
    fn a_key_during_a_drag_saves_the_draft_then_steps_from_it() {
        let mut r = DockResize::default();
        let now = right(0.0);
        r.start(1000.0, 1.0, None, &now);
        r.drag(970.0, &now);
        assert_eq!(
            r.key(DockKey::Left, &now),
            Some(vec![
                Commit {
                    target: Target::Width,
                    value: 310.0
                },
                Commit {
                    target: Target::Width,
                    value: 320.0
                },
            ])
        );
        assert!(!r.is_resizing(&now));
    }
}
