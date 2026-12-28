//! Layout invariants (#2022): a checker for any rendered surface.
//!
//! Per-item tests assert where one element sits in one configuration, so a
//! grid that overflows only at 150% zoom, or only once the scrollbar shows,
//! slips past all of them. This module states what must hold for every
//! surface, in every configuration, and checks it on the last drawn frame:
//!
//! 1. **Contained**: every visible item lies inside the surface's content
//!    on the axis it does not scroll along (items cut by the scroll edge
//!    are fine), and every item nested in a container (a Folder Peek panel
//!    or card, a Miller column) lies inside that container's width. A
//!    `sideways` surface (Details wider than its pane) may overflow
//!    horizontally.
//! 2. **No overlap**: no two visible items, or containers, overlap.
//! 3. **Spans and grids**: rows span their container; grid tracks are
//!    equal, evenly spaced, and fill the width with equal side padding, as
//!    CSS `repeat(n, minmax(0, 1fr))` lays them out.
//! 4. **Gutter**: nothing sits under a scrollbar that shows (the
//!    `scrollbar-strip` that `ui::scrollbar` draws while its bar shows).
//!    A box the bar is drawn inside of is the scroller's frame, as CSS's
//!    `overflow: auto` box holds its own bar, not something under it.
//! 5. **Text**: a label is laid out inside the item or part that owns it,
//!    so it is wrapped or ellipsised, never painted past its cell.
//! 6. **Image**: a picture (a thumbnail's bitmap) is painted inside the
//!    frame that holds it on both axes, as CSS `object-fit: cover` in an
//!    `overflow: hidden` box crops it; a portrait photo never runs down
//!    over its label or the next row.
//!
//! [`check`] is pure: build a [`Surface`] by hand to test it, or collect
//! one from a window with [`collect`] (any scope, your own [`Role`]
//! classification) or [`pane_surface`] (a file-list pane in any view).
//! [`assert_clean`] panics with every violation found.
#![allow(dead_code)]

use explorer_gpui::domain::navigation::ViewMode;
use explorer_gpui::ui::pane::PaneView;
use explorer_gpui::ui::theme::Tokens;
use gpui_kit::base::test_support as observe;
use gpui_kit::{App, Bounds, Pixels, Window};

/// Slack for zoomed design pixels rounding to whole pixels.
pub const TOLERANCE: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect { x0, y0, x1, y1 }
    }

    pub fn of(b: Bounds<Pixels>) -> Rect {
        Rect::new(
            f32::from(b.left()),
            f32::from(b.top()),
            f32::from(b.right()),
            f32::from(b.bottom()),
        )
    }

    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    /// The common part, if it has area.
    pub fn intersect(&self, o: &Rect) -> Option<Rect> {
        let r = Rect::new(
            self.x0.max(o.x0),
            self.y0.max(o.y0),
            self.x1.min(o.x1),
            self.y1.min(o.y1),
        );
        (r.width() > 0.0 && r.height() > 0.0).then_some(r)
    }

    fn within_x(&self, o: &Rect) -> bool {
        self.x0 >= o.x0 - TOLERANCE && self.x1 <= o.x1 + TOLERANCE
    }

    fn within_y(&self, o: &Rect) -> bool {
        self.y0 >= o.y0 - TOLERANCE && self.y1 <= o.y1 + TOLERANCE
    }
}

/// The axis a surface scrolls along: items may be cut at its two edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
}

/// What a node is, which decides the rules it takes part in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// A listed thing: a row, a tile, a column entry, a header cell.
    /// Contained, never overlapping another item, never under the gutter.
    Item,
    /// A box holding items that scroll inside it (a Folder Peek panel or
    /// card, a Miller column). Contained like an item; its items lie
    /// inside its width and are clipped to it.
    Container,
    /// A scroller that clips what is inside it and constrains nothing
    /// (the Details grid's sideways scroller).
    Clip,
    /// A piece of an item (icon, label box, caret, thumbnail, chip): lies
    /// inside the item that owns it.
    Part,
    /// A picture painted in a frame (a thumbnail's bitmap in its square):
    /// lies inside its parent node on both axes.
    Image,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: String,
    pub role: Role,
    pub rect: Rect,
    /// The nearest enclosing node, by element path.
    pub parent: Option<usize>,
}

/// Rendered text and the deepest node it was painted in.
#[derive(Clone, Debug)]
pub struct Text {
    pub text: String,
    pub rect: Rect,
    pub owner: Option<usize>,
}

/// Rows that must span `x0..x1` (Details rows across the grid).
#[derive(Clone, Debug)]
pub struct Span {
    pub name: String,
    pub x0: f32,
    pub x1: f32,
    pub rows: Vec<Rect>,
}

/// A grid of equal tracks (`repeat(columns, minmax(0, 1fr))`) between
/// `left` and `right`, inset by `pad` on both sides.
#[derive(Clone, Debug)]
pub struct Grid {
    pub name: String,
    pub left: f32,
    pub right: f32,
    pub pad: f32,
    pub columns: usize,
    /// The narrowest a track may be (`gridMinWidth`), unless one column
    /// is all that is left.
    pub min_track: f32,
    pub tiles: Vec<Rect>,
}

#[derive(Clone, Debug)]
pub struct Surface {
    pub name: String,
    /// The scroller's box, its scrollbar strip included.
    pub content: Rect,
    pub scroll: Axis,
    /// Items may run past the content across the scroll axis: sideways on
    /// a vertically scrolling surface (Details wider than its pane), or
    /// downward on a sideways one (a List flow shorter than its 4-row
    /// floor, which scrolls down too).
    pub sideways: bool,
    /// The strips of the scrollbars that show.
    pub bars: Vec<Rect>,
    /// The ids of the boxes a bar is drawn inside of: its scrollers'
    /// frames, which hold the bar rather than sit under it.
    pub bar_owners: Vec<String>,
    pub nodes: Vec<Node>,
    pub texts: Vec<Text>,
    pub spans: Vec<Span>,
    pub grids: Vec<Grid>,
}

impl Surface {
    pub fn new(name: impl Into<String>, content: Rect, scroll: Axis) -> Surface {
        Surface {
            name: name.into(),
            content,
            scroll,
            sideways: false,
            bars: Vec::new(),
            bar_owners: Vec::new(),
            nodes: Vec::new(),
            texts: Vec::new(),
            spans: Vec::new(),
            grids: Vec::new(),
        }
    }

    /// Adds a node and returns its index.
    pub fn node(&mut self, id: &str, role: Role, rect: Rect, parent: Option<usize>) -> usize {
        self.nodes.push(Node {
            id: id.to_string(),
            role,
            rect,
            parent,
        });
        self.nodes.len() - 1
    }

    fn ancestors(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.nodes[i].parent, move |&p| self.nodes[p].parent)
    }

    fn is_ancestor(&self, a: usize, of: usize) -> bool {
        self.ancestors(of).any(|p| p == a)
    }

    /// The nearest container a node sits in.
    fn container(&self, i: usize) -> Option<usize> {
        self.ancestors(i)
            .find(|&p| self.nodes[p].role == Role::Container)
    }

    /// The item a part belongs to.
    fn owner_item(&self, i: usize) -> Option<usize> {
        self.ancestors(i)
            .find(|&p| self.nodes[p].role == Role::Item)
    }

    /// What of a node shows: its box clipped to the content and to every
    /// container and clip around it.
    pub fn visible(&self, i: usize) -> Option<Rect> {
        let mut r = self.nodes[i].rect.intersect(&self.content)?;
        for p in self.ancestors(i) {
            if matches!(self.nodes[p].role, Role::Container | Role::Clip) {
                r = r.intersect(&self.nodes[p].rect)?;
            }
        }
        Some(r)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Contained,
    Overlap,
    Span,
    Grid,
    Gutter,
    Text,
    Image,
}

#[derive(Clone, Debug)]
pub struct Violation {
    pub rule: Rule,
    pub detail: String,
}

fn fmt(r: &Rect) -> String {
    format!(
        "[{:.1},{:.1} {:.1}x{:.1}]",
        r.x0,
        r.y0,
        r.width(),
        r.height()
    )
}

/// Every invariant `s` breaks.
pub fn check(s: &Surface) -> Vec<Violation> {
    let mut out = Vec::new();
    let mut push = |rule, detail: String| out.push(Violation { rule, detail });
    let boxes: Vec<usize> = (0..s.nodes.len())
        .filter(|&i| matches!(s.nodes[i].role, Role::Item | Role::Container))
        .collect();
    let visible: Vec<Option<Rect>> = (0..s.nodes.len()).map(|i| s.visible(i)).collect();

    // 1. Contained.
    for &i in &boxes {
        let n = &s.nodes[i];
        if visible[i].is_none() {
            continue;
        }
        match s.container(i) {
            Some(c) => {
                let parent = &s.nodes[c];
                if !n.rect.within_x(&parent.rect) {
                    push(
                        Rule::Contained,
                        format!(
                            "{} {} runs out of its container {} {}",
                            n.id,
                            fmt(&n.rect),
                            parent.id,
                            fmt(&parent.rect)
                        ),
                    );
                }
            }
            None => {
                let ok = match s.scroll {
                    Axis::Y => s.sideways || n.rect.within_x(&s.content),
                    Axis::X => s.sideways || n.rect.within_y(&s.content),
                };
                if !ok {
                    push(
                        Rule::Contained,
                        format!(
                            "{} {} runs out of the content {}",
                            n.id,
                            fmt(&n.rect),
                            fmt(&s.content)
                        ),
                    );
                }
            }
        }
    }
    for i in 0..s.nodes.len() {
        let n = &s.nodes[i];
        if n.role != Role::Part || visible[i].is_none() {
            continue;
        }
        if let Some(o) = s.owner_item(i) {
            let item = &s.nodes[o];
            if !(n.rect.within_x(&item.rect) && n.rect.within_y(&item.rect)) {
                push(
                    Rule::Contained,
                    format!(
                        "{} {} runs out of its item {} {}",
                        n.id,
                        fmt(&n.rect),
                        item.id,
                        fmt(&item.rect)
                    ),
                );
            }
        }
    }

    // 6. Images inside their frames (both axes, before any clipping: the
    // bitmap is what paints, whatever scrolls).
    for (i, n) in s.nodes.iter().enumerate() {
        if n.role != Role::Image || visible[i].is_none() {
            continue;
        }
        let Some(frame) = n.parent.map(|p| &s.nodes[p]) else {
            continue;
        };
        if !(n.rect.within_x(&frame.rect) && n.rect.within_y(&frame.rect)) {
            push(
                Rule::Image,
                format!(
                    "{} {} is painted past its frame {} {}",
                    n.id,
                    fmt(&n.rect),
                    frame.id,
                    fmt(&frame.rect)
                ),
            );
        }
    }

    // 2. No overlap (what shows of each).
    for (a_ix, &a) in boxes.iter().enumerate() {
        let Some(va) = visible[a] else { continue };
        for &b in &boxes[a_ix + 1..] {
            let Some(vb) = visible[b] else { continue };
            if s.is_ancestor(a, b) || s.is_ancestor(b, a) {
                continue;
            }
            if let Some(o) = va.intersect(&vb) {
                if o.width() > TOLERANCE && o.height() > TOLERANCE {
                    push(
                        Rule::Overlap,
                        format!(
                            "{} {} overlaps {} {}",
                            s.nodes[a].id,
                            fmt(&va),
                            s.nodes[b].id,
                            fmt(&vb)
                        ),
                    );
                }
            }
        }
    }

    // 3. Spans.
    for span in &s.spans {
        for r in &span.rows {
            if (r.x0 - span.x0).abs() > TOLERANCE || (r.x1 - span.x1).abs() > TOLERANCE {
                push(
                    Rule::Span,
                    format!(
                        "{}: row {} does not span {:.1}..{:.1}",
                        span.name,
                        fmt(r),
                        span.x0,
                        span.x1
                    ),
                );
            }
        }
    }
    // 3. Grids.
    for g in &s.grids {
        check_grid(g, &mut push);
    }

    // 4. Gutter.
    for bar in &s.bars {
        for &i in &boxes {
            let Some(v) = visible[i] else { continue };
            if s.bar_owners.contains(&s.nodes[i].id) {
                continue;
            }
            if let Some(o) = v.intersect(bar) {
                if o.width() > TOLERANCE && o.height() > TOLERANCE {
                    push(
                        Rule::Gutter,
                        format!(
                            "{} {} sits under the scrollbar {}",
                            s.nodes[i].id,
                            fmt(&v),
                            fmt(bar)
                        ),
                    );
                }
            }
        }
    }

    // 5. Text. A label whose nearest node is a scroll port (a `Clip`: the
    // List flow, the Details port) is cut by that port's edge as it
    // scrolls, which paints nothing past it; it has no cell of its own.
    for t in &s.texts {
        let Some(o) = t.owner else { continue };
        if visible[o].is_none() {
            continue;
        }
        let owner = &s.nodes[o];
        if !(t.rect.within_x(&owner.rect) && t.rect.within_y(&owner.rect)) {
            push(
                Rule::Text,
                format!(
                    "{:?} {} is painted past {} {}",
                    t.text,
                    fmt(&t.rect),
                    owner.id,
                    fmt(&owner.rect)
                ),
            );
        }
    }
    out
}

fn check_grid(g: &Grid, push: &mut impl FnMut(Rule, String)) {
    let mut rows: Vec<Vec<Rect>> = Vec::new();
    let mut tiles = g.tiles.clone();
    tiles.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    for t in tiles {
        match rows.last_mut() {
            Some(row) if (row[0].y0 - t.y0).abs() <= TOLERANCE => row.push(t),
            _ => rows.push(vec![t]),
        }
    }
    let last = rows.len().saturating_sub(1);
    let inner = g.right - g.left - 2.0 * g.pad;
    let gaps = |row: &[Rect]| -> Vec<f32> { row.windows(2).map(|w| w[1].x0 - w[0].x1).collect() };
    let mut expected_gap: Option<f32> = None;
    for (r, row) in rows.iter().enumerate() {
        let name = &g.name;
        if row.len() > g.columns {
            push(
                Rule::Grid,
                format!(
                    "{name}: a row holds {} tiles in {} columns",
                    row.len(),
                    g.columns
                ),
            );
        }
        if row.len() < g.columns && r != last {
            push(
                Rule::Grid,
                format!(
                    "{name}: row {r} holds {} of {} columns before the last row",
                    row.len(),
                    g.columns
                ),
            );
        }
        let widths: Vec<f32> = row.iter().map(Rect::width).collect();
        let (lo, hi) = widths
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), w| (lo.min(*w), hi.max(*w)));
        if hi - lo > TOLERANCE {
            push(Rule::Grid, format!("{name}: unequal tracks {widths:?}"));
        }
        if g.columns > 1 && lo < g.min_track - TOLERANCE {
            push(
                Rule::Grid,
                format!(
                    "{name}: track {lo:.1} is under the minimum {:.1}",
                    g.min_track
                ),
            );
        }
        for gap in gaps(row) {
            match expected_gap {
                None => expected_gap = Some(gap),
                Some(e) if (gap - e).abs() > TOLERANCE => {
                    push(Rule::Grid, format!("{name}: uneven gaps {:?}", gaps(row)))
                }
                Some(_) => {}
            }
        }
        let first = row[0];
        if (first.x0 - (g.left + g.pad)).abs() > TOLERANCE {
            push(
                Rule::Grid,
                format!(
                    "{name}: row {r} starts at {:.1}, not {:.1}",
                    first.x0,
                    g.left + g.pad
                ),
            );
        }
        // A full row fills the width: tracks of `inner / columns`.
        if row.len() == g.columns {
            let end = row[row.len() - 1].x1;
            if (end - (g.right - g.pad)).abs() > TOLERANCE + 0.5 {
                push(
                    Rule::Grid,
                    format!(
                        "{name}: full row {r} ends at {end:.1}, not {:.1} (inner width {inner:.1})",
                        g.right - g.pad
                    ),
                );
            }
        }
    }
}

/// Panics listing every violation, with `context` (the configuration).
pub fn assert_clean(s: &Surface, context: &str) {
    let found = check(s);
    if found.is_empty() {
        return;
    }
    let shown: Vec<String> = found
        .iter()
        .take(12)
        .map(|v| format!("  {:?}: {}", v.rule, v.detail))
        .collect();
    panic!(
        "{} layout invariants broken in {} ({context}):\n{}{}",
        found.len(),
        s.name,
        shown.join("\n"),
        if found.len() > shown.len() {
            "\n  …"
        } else {
            ""
        }
    );
}

// ── The preview pane ──────────────────────────────────────────────────────

/// The scrollers inside the preview's content: their texts run along the
/// axis they scroll.
pub const PREVIEW_SCROLLERS: [&str; 5] = [
    "preview-document",
    "preview-text",
    "preview-code",
    "preview-csv",
    "preview-folder-rows",
];

/// Scrollers that scroll sideways: wide code blocks, Markdown tables, the
/// CSV table and an SCM diff's lines (`overflow: auto`).
pub fn is_sideways_scroller(id: &str) -> bool {
    id == "preview-csv"
        || id == "preview-diff-lines"
        // The video player scrolls both ways (`overflow: auto`, #972).
        || id == "video-preview"
        || id.starts_with("md-table")
        || (id.starts_with("md-code") && !id.starts_with("md-code-line"))
}

/// The preview as last drawn, as a layout surface: its header, info and
/// content regions are items (contained, never overlapping); what scrolls
/// inside the content clips; every text lies in its region. Text in a
/// vertical scroller must lie inside it across (wrapped, not cut off at its
/// side) and is then left out, since it runs on below the fold.
pub fn preview_surface(window: &Window, pane: Rect, at: &str) -> Surface {
    let mut s = {
        collect(
            window,
            "preview",
            &["preview-pane"],
            pane,
            Axis::Y,
            |id| match id {
                "preview-filename" | "preview-type" | "preview-info" | "preview-content"
                | "diff-actions" | "preview-diff-info" => Some(Role::Item),
                "preview-document"
                | "preview-text"
                | "preview-code"
                | "preview-folder-rows"
                | "preview-checker" => Some(Role::Clip),
                _ if is_sideways_scroller(id) => Some(Role::Clip),
                _ => None,
            },
        )
    };
    let nodes = s.nodes.clone();
    let content = nodes
        .iter()
        .find(|n| n.id == "preview-content")
        .map_or(pane, |n| n.rect);
    for n in nodes.iter().filter(|n| is_sideways_scroller(&n.id)) {
        let c = content;
        assert!(
            n.rect.x0 >= c.x0 - 0.5 && n.rect.x1 <= c.x1 + 0.5,
            "{at}: the scroller {} {:?} lies inside the content {c:?} (the diff: the pane)",
            n.id,
            n.rect
        );
    }
    s.texts.retain(|t| {
        let Some(owner) = t.owner.map(|o| &nodes[o]) else {
            return true;
        };
        if is_sideways_scroller(&owner.id) {
            // Clipped by its scroller, which lies inside the content.
            return false;
        }
        if !PREVIEW_SCROLLERS.contains(&owner.id.as_str()) {
            return true;
        }
        {
            assert!(
                t.rect.x0 >= owner.rect.x0 - 0.5 && t.rect.x1 <= owner.rect.x1 + 0.5,
                "{at}: {:?} runs past the side of {} {:?}",
                t.text.chars().take(40).collect::<String>(),
                owner.id,
                owner.rect
            );
        }
        false
    });
    s
}

// ── Collecting from a window ───────────────────────────────────────────────

/// One observed element: its path (as strings) and bounds.
#[derive(Clone, Debug)]
pub struct Observed {
    pub path: Vec<String>,
    pub rect: Rect,
}

impl Observed {
    pub fn id(&self) -> &str {
        self.path.last().map(String::as_str).unwrap_or("")
    }
}

/// Every element observed (`.test_support()`) in the last frame whose path
/// passes through an element named `scope`.
pub fn observed(window: &Window, scope: &str) -> Vec<Observed> {
    observe::snapshots(window)
        .into_iter()
        .map(|s| Observed {
            path: s.path().iter().map(|e| e.to_string()).collect(),
            rect: Rect::of(s.bounds()),
        })
        .filter(|o| o.path.iter().any(|p| p == scope))
        .collect()
}

/// A surface over the elements under `scopes`: `classify` gives each
/// element id its role (`None` leaves it out). Parents follow element
/// paths; texts are owned by the deepest node on theirs.
pub fn collect(
    window: &Window,
    name: &str,
    scopes: &[&str],
    content: Rect,
    scroll: Axis,
    classify: impl Fn(&str) -> Option<Role>,
) -> Surface {
    let mut s = Surface::new(name, content, scroll);
    let mut els: Vec<(Observed, Role)> = scopes
        .iter()
        .flat_map(|scope| observed(window, scope))
        .filter_map(|o| classify(o.id()).map(|r| (o, r)))
        .collect();
    // Parents before children.
    els.sort_by_key(|(o, _)| o.path.len());
    // A bar scrolled out of view under an outer scroller (a Markdown code
    // block's) covers nothing.
    let strips: Vec<Observed> = observe::snapshots(window)
        .into_iter()
        .filter(|e| e.visible())
        .map(|e| Observed {
            path: e.path().iter().map(|p| p.to_string()).collect(),
            rect: Rect::of(e.bounds()),
        })
        .filter(|o| {
            o.id() == "scrollbar-strip" && scopes.iter().any(|sc| o.path.iter().any(|p| p == sc))
        })
        .collect();
    s.bars = strips.iter().map(|o| o.rect).collect();
    s.bar_owners = strips
        .iter()
        .flat_map(|o| o.path.iter().filter(|p| classify(p).is_some()).cloned())
        .collect();
    let mut index: std::collections::HashMap<Vec<String>, usize> = Default::default();
    for (o, role) in els {
        let parent = (1..o.path.len())
            .rev()
            .find_map(|n| index.get(&o.path[..n]).copied());
        let i = s.node(o.id(), role, o.rect, parent);
        index.insert(o.path.clone(), i);
    }
    for t in observe::texts(window) {
        let path: Vec<String> = t.path().iter().map(|e| e.to_string()).collect();
        if !scopes.iter().any(|sc| path.iter().any(|p| p == sc)) || !t.visible() {
            continue;
        }
        let owner = (1..=path.len())
            .rev()
            .find_map(|n| index.get(&path[..n]).copied());
        s.texts.push(Text {
            text: t.text().to_string(),
            rect: Rect::of(t.bounds()),
            owner,
        });
    }
    s
}

/// How a file-list pane's element ids map to roles.
pub fn pane_role(id: &str) -> Option<Role> {
    const ITEMS: &[&str] = &["entry-", "miller-entry-", "peek-state-", "col-cell-"];
    const CONTAINERS: &[&str] = &["list-card-", "miller-col-"];
    const PARTS: &[&str] = &[
        "icon-",
        "ghost-",
        "caret-",
        "tile-name-",
        "tile-thumb",
        "row-thumb",
        "folder-thumb-",
        "git-",
        "peek-open-",
        "miller-chevron-",
        // "+N more" / "Less": a control, in the flow or on a card's edge;
        // its label is held to its box.
        "list-more-",
        "list-less-",
    ];
    if id.starts_with("thumb-img") {
        Some(Role::Image)
    } else if id == "create-row" || ITEMS.iter().any(|p| id.starts_with(p)) {
        Some(Role::Item)
    } else if id == "details-scroll" || id == "details-rows-port" || id == "list-flow" {
        Some(Role::Clip)
    } else if (id.starts_with("tile-panel-")
        && !id.starts_with("tile-panel-close-")
        // The resize grip straddles its panel's far edge by design.
        && !id.starts_with("tile-panel-grip-")
        // A fade lies over the tiles it fades, as a List card's does.
        && !id.starts_with("tile-panel-fade-"))
        || (CONTAINERS.iter().any(|p| id.starts_with(p)) && !id.starts_with("list-card-fade-"))
    {
        Some(Role::Container)
    } else if PARTS.iter().any(|p| id.starts_with(p)) {
        Some(Role::Part)
    } else {
        None
    }
}

fn find(window: &Window, scope: &str, id: &str) -> Option<Rect> {
    observed(window, scope)
        .into_iter()
        .find(|o| o.id() == id)
        .map(|o| o.rect)
}

/// The pane `pane` as last drawn, with the rules of its view: what scrolls
/// which way, which rows span the Details grid and the Tiles grid's
/// tracks. Miller columns beside the list are
/// checked against the pane's whole box.
pub fn pane_surface(window: &Window, pane: &PaneView, cx: &App) -> Surface {
    let tk = Tokens::get(cx);
    let id = pane.id;
    let scope = format!("pane-{id}");
    let miller = format!("miller-{id}");
    let list = find(window, &scope, &scope).expect("the pane is drawn");
    let state = &pane.state;
    let settings = &explorer_gpui::ui::app_state::AppState::get(cx).settings;
    let flow = state.view == ViewMode::List && settings.folder_peek;
    let scroll = if flow { Axis::X } else { Axis::Y };
    let mut s = collect(
        window,
        &format!("pane {id} ({:?})", state.view),
        &[&scope],
        list,
        scroll,
        pane_role,
    );
    // A List flow shorter than its 4-row floor scrolls down too
    // (DV-PR1-1): its rows may run past the content's bottom.
    s.sideways = flow && find(window, &scope, "list-vbar").is_some();
    // Miller columns sit beside the list: their own surface.
    if let Some(m) = find(window, &miller, &miller) {
        let columns = collect(window, "miller", &[&miller], m, Axis::Y, pane_role);
        let base = s.nodes.len();
        s.bars.extend(columns.bars);
        s.bar_owners.extend(columns.bar_owners);
        for n in columns.nodes {
            s.nodes.push(Node {
                parent: n.parent.map(|p| p + base),
                ..n
            });
        }
        s.texts.extend(columns.texts.into_iter().map(|t| Text {
            owner: t.owner.map(|o| o + base),
            ..t
        }));
        s.content = Rect::new(m.x0.min(list.x0), list.y0, list.x1, list.y1);
    }
    let top_level: Vec<usize> = (0..s.nodes.len())
        .filter(|&i| {
            // The create row takes the first slot as an entry does.
            (s.nodes[i].id.starts_with("entry-") || s.nodes[i].id == "create-row")
                && s.container(i).is_none()
                && s.nodes[i].rect.x0 >= list.x0 - TOLERANCE
        })
        .collect();
    // The list's own vertical bar, if it shows.
    let vbar = s
        .bars
        .iter()
        .find(|b| b.height() > b.width() && b.x1 >= list.x1 - TOLERANCE && b.x0 >= list.x0)
        .copied();
    match state.view {
        ViewMode::Details => {
            if let (Some(grid), Some(port), Some(rows_port)) = (
                find(window, &scope, "details-grid"),
                find(window, &scope, "details-scroll"),
                find(window, &scope, "details-rows-port"),
            ) {
                s.sideways = grid.width() > port.width() + TOLERANCE;
                // Every row spans the rows' port (the grid less the
                // vertical bar's gutter), less the layout's row inset
                // (`DetailsView.svelte`: `.details-row { margin-inline:
                // var(--layout-row-inset, 0px) }`; Soft Cards sets 3px).
                let inset = explorer_gpui::ui::layout::tokens(window, cx)
                    .row_style
                    .inset
                    * tk.scale;
                let rows = top_level.iter().map(|&i| s.nodes[i].rect).collect();
                s.spans.push(Span {
                    name: "details rows".into(),
                    x0: rows_port.x0 + inset,
                    x1: rows_port.x1 - inset,
                    rows,
                });
            }
        }
        // Photos sit in rows of their own widths, on no tracks.
        ViewMode::Tiles if state.shows_images() => {}
        ViewMode::Tiles if state.tree().is_none() => {
            // `autoFillColumns(contentWidth - 16, gridMinWidth, gap)` over
            // the pane's width (not the scrollport's), and tracks of
            // `minmax(0, 1fr)` over what the scrollbar leaves. What a bar
            // wider than the padding needs beyond it stays clear without
            // one too, for the bar a peek may bring (#2508).
            let layout = state.tile_layout;
            let design = list.width() / tk.scale - 16.0;
            let columns =
                (((design + layout.gap) / (layout.min_width + layout.gap)).floor() as usize).max(1);
            let spare = (tk.scrollbar().gutter - 8.0).max(0.0) * tk.scale;
            let right = vbar.map_or(list.x1 - spare, |b| b.x0);
            let gutter = list.x1 - right;
            s.grids.push(Grid {
                name: "tiles".into(),
                left: list.x0,
                right,
                pad: 8.0 * tk.scale,
                columns,
                min_track: layout.min_width * tk.scale - gutter / columns as f32,
                tiles: top_level.iter().map(|&i| s.nodes[i].rect).collect(),
            });
        }
        _ => {}
    }
    s
}
