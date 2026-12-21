//! Markdown math out of process (#1393; the WebView typesets with KaTeX,
//! `domain/katex-typesetter.ts`). A file's TeX is untrusted input (macro
//! expansion, user sizes), so the helper child (`model::svg_raster`, under
//! its hard limits) lays each formula out with KaTeX's own algorithm
//! (katex-native over katex-rs, KaTeX's fonts and metrics) and draws it
//! with resvg; the shell only places the pictures.
//!
//! One request carries a document's formulas still to draw (at most
//! [`MAX_FORMULAS`], each at most [`MAX_TEX_LENGTH`] bytes as the WebView
//! leaves longer ones literal), the pixels per em and the text colour; the
//! answer carries, per formula, its picture and baseline, or the error
//! KaTeX reports (the WebView's `throwOnError: false` then shows the
//! source in `#cc0000`).

use std::io::{self, Read, Write};
use std::sync::{Arc, OnceLock};

use crate::domain::image_budget::RGBA;
use crate::model::svg_raster::{wire, Malformed};
use crate::model::svg_worker::{Exchange, Lane};
use explorer_platform::thumbnails::MAX_IMAGE_ALLOC_BYTES;

pub const REQUEST: &[u8; 8] = b"TEMATH1\0";
const RESPONSE: &[u8; 8] = b"TEMATHR1";

/// Formulas longer than this stay literal text (`markdown-math.ts`).
pub const MAX_TEX_LENGTH: usize = 5_000;
/// The most formulas one request carries.
pub const MAX_FORMULAS: usize = 512;
/// The widest or tallest formula picture.
pub const MAX_SIDE: u32 = 4096;
/// The most device pixels per em a formula is drawn at.
pub const MAX_PX_PER_EM: f32 = 256.0;
/// The longest error message kept.
const MAX_MESSAGE: usize = 256;
/// The child's answer for a formula drawn past the request's decode
/// budget ([`render`]): not the formula's fault, so the shell shows it as
/// too large to display, never as KaTeX's red error (PV-a-R1).
pub const PAST_BUDGET: &str = "past the document's math budget";

/// One formula to typeset.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Formula {
    pub tex: String,
    pub display: bool,
}

/// A request: the formulas, at `px_per_em` device pixels per em, in
/// `color` (straight RGBA) wherever a formula sets none.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub px_per_em: f32,
    pub color: [u8; 4],
    pub formulas: Vec<Formula>,
}

#[cfg(any(test, feature = "test-support"))]
impl Request {
    /// What the test build's faults read (`svg_raster::fault`).
    pub fn faults(&self) -> String {
        self.formulas.iter().map(|f| f.tex.as_str()).collect()
    }
}

/// A drawn formula: BGRA pixels, and its baseline in pixels from the top.
#[derive(Clone)]
pub struct Drawn {
    pub frame: image::Frame,
    pub baseline: f32,
}

/// One formula's answer: drawn, or KaTeX's error.
pub type Typeset = Result<Drawn, String>;

impl std::fmt::Debug for Drawn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Drawn")
            .field("size", &self.frame.buffer().dimensions())
            .field("baseline", &self.baseline)
            .finish()
    }
}

// ── The parent's side ─────────────────────────────────────────────────────

/// Typesets a request's formulas in the helper.
pub struct MathJob(pub Arc<Request>);

impl Exchange for MathJob {
    fn lane(&self) -> Lane {
        Lane::Document
    }

    type Answer = Vec<Typeset>;

    fn sides(&self) -> &[u32] {
        &[MAX_SIDE]
    }

    fn write(&self, out: &mut dyn Write, _: u32) -> io::Result<()> {
        let mut out = out;
        write_request(&mut out, &self.0)
    }

    fn read(&self, input: &mut dyn Read, _: u32) -> Result<Option<Self::Answer>, Malformed> {
        let mut input = input;
        read_response(&mut input, self.0.formulas.len()).map(Some)
    }
}

// ── The protocol ──────────────────────────────────────────────────────────

pub fn write_request(out: &mut impl Write, request: &Request) -> io::Result<()> {
    out.write_all(REQUEST)?;
    out.write_all(&request.px_per_em.to_bits().to_le_bytes())?;
    out.write_all(&request.color)?;
    let formulas = &request.formulas[..request.formulas.len().min(MAX_FORMULAS)];
    out.write_all(&(formulas.len() as u32).to_le_bytes())?;
    for formula in formulas {
        out.write_all(&[formula.display as u8])?;
        wire::put_text(out, &formula.tex, MAX_TEX_LENGTH)?;
    }
    out.flush()
}

/// A request after its tag.
pub fn read_request(input: &mut impl Read) -> Result<Request, Malformed> {
    let px_per_em = wire::f32(input)?;
    if !(px_per_em > 0.0 && px_per_em <= MAX_PX_PER_EM) {
        return Err(Malformed);
    }
    let mut color = [0u8; 4];
    for c in &mut color {
        *c = wire::u8(input)?;
    }
    let count = wire::u32(input)? as usize;
    if count > MAX_FORMULAS {
        return Err(Malformed);
    }
    let formulas = (0..count)
        .map(|_| {
            let display = match wire::u8(input)? {
                0 => false,
                1 => true,
                _ => return Err(Malformed),
            };
            let tex = wire::text(input, MAX_TEX_LENGTH as u64)?;
            Ok(Formula { tex, display })
        })
        .collect::<Result<_, _>>()?;
    Ok(Request {
        px_per_em,
        color,
        formulas,
    })
}

pub fn write_response(out: &mut impl Write, answers: &[Typeset]) -> io::Result<()> {
    out.write_all(RESPONSE)?;
    out.write_all(&(answers.len() as u32).to_le_bytes())?;
    for answer in answers {
        match answer {
            Ok(drawn) => {
                out.write_all(&[0])?;
                out.write_all(&drawn.baseline.to_bits().to_le_bytes())?;
                wire::put_frame(out, &drawn.frame)?;
            }
            Err(message) => {
                out.write_all(&[1])?;
                wire::put_text(out, message, MAX_MESSAGE)?;
            }
        }
    }
    out.flush()
}

/// The answer for `expected` formulas: exactly that many, every picture
/// within [`MAX_SIDE`] and all of them within the decode budget together.
pub fn read_response(input: &mut impl Read, expected: usize) -> Result<Vec<Typeset>, Malformed> {
    if &wire::tag(input)? != RESPONSE {
        return Err(Malformed);
    }
    if wire::u32(input)? as usize != expected.min(MAX_FORMULAS) {
        return Err(Malformed);
    }
    let mut budget = MAX_IMAGE_ALLOC_BYTES;
    let mut out = Vec::with_capacity(expected);
    for _ in 0..expected.min(MAX_FORMULAS) {
        out.push(match wire::u8(input)? {
            0 => {
                let baseline = wire::f32(input)?;
                let frame = wire::frame(input, MAX_SIDE)?;
                let (w, h) = frame.buffer().dimensions();
                budget = budget
                    .checked_sub(w as u64 * h as u64 * RGBA)
                    .ok_or(Malformed)?;
                Ok(Drawn { frame, baseline })
            }
            1 => Err(wire::text(input, MAX_MESSAGE as u64)?),
            _ => return Err(Malformed),
        });
    }
    wire::end(input)?;
    Ok(out)
}

// ── The child's side ──────────────────────────────────────────────────────

/// KaTeX's settings as the WebView passes them (`katex-typesetter.ts`):
/// no trust, non-strict, macro expansion and user sizes bounded.
fn settings(display: bool) -> katex_native::katex::Settings {
    use katex_native::katex::{Settings, StrictSetting, TrustSetting};
    let mut settings = Settings::builder().display_mode(display).build();
    settings.max_expand = 1000;
    settings.max_size = 50.0;
    settings.strict = StrictSetting::Bool(false);
    settings.trust = TrustSetting::Bool(false);
    settings
}

/// resvg options with KaTeX's fonts registered under their real styles
/// (the files' own flags cannot tell Main Regular from Main Italic), and
/// no other font: a formula never draws in a system face.
fn svg_options() -> &'static usvg::Options<'static> {
    static OPTIONS: OnceLock<usvg::Options<'static>> = OnceLock::new();
    OPTIONS.get_or_init(|| {
        use usvg::fontdb;
        let mut db = fontdb::Database::new();
        for file in katex_native::FONTS {
            db.push_face_info(fontdb::FaceInfo {
                id: fontdb::ID::dummy(),
                source: fontdb::Source::Binary(Arc::new(file.data)),
                index: 0,
                families: vec![(
                    file.font.family.name().to_owned(),
                    fontdb::Language::English_UnitedStates,
                )],
                post_script_name: file.postscript_name(),
                style: if file.font.italic {
                    fontdb::Style::Italic
                } else {
                    fontdb::Style::Normal
                },
                weight: if file.font.bold {
                    fontdb::Weight::BOLD
                } else {
                    fontdb::Weight::NORMAL
                },
                stretch: fontdb::Stretch::Normal,
                monospaced: false,
            });
        }
        usvg::Options {
            fontdb: Arc::new(db),
            ..usvg::Options::default()
        }
    })
}

/// One formula typeset and drawn (child only).
pub fn typeset(
    ctx: &katex_native::katex::KatexContext,
    formula: &Formula,
    px_per_em: f32,
    color: [u8; 4],
) -> Typeset {
    if formula.tex.len() > MAX_TEX_LENGTH {
        return Err("formula too long".into());
    }
    let layout = katex_native::layout_with(ctx, &formula.tex, &settings(formula.display))
        .map_err(katex_error)?;
    // A tag (`\tag`) is drawn after the formula, not against the pane's
    // edge: the pane places the whole picture.
    let css = format!(
        "rgba({},{},{},{})",
        color[0],
        color[1],
        color[2],
        f64::from(color[3]) / 255.0
    );
    let px = f64::from(px_per_em);
    let tag = layout.tag.as_ref();
    // The box `to_svg` draws, in ems from the baseline's left end.
    let width = layout.width + tag.map_or(0.0, |t| 1.0 + t.width);
    let height = layout.height.max(tag.map_or(0.0, |t| t.height));
    let depth = layout.depth.max(tag.map_or(0.0, |t| t.depth));
    let fits = |w: f64, h: f64| {
        w.is_finite()
            && h.is_finite()
            && w * px <= f64::from(MAX_SIDE)
            && h * px <= f64::from(MAX_SIDE)
    };
    if !fits(width, height + depth) {
        return Err("formula too large".into());
    }
    let source = katex_native::svg::to_svg(&layout, px, &css);
    let (source, top) = if width > 0.0 && height + depth > 0.0 {
        (source, height)
    } else {
        // No area (`\rlap`, a negative `\kern`, nothing at all): usvg
        // refuses the empty canvas, while KaTeX lets the ink overflow its
        // box. The picture spans the box and the ink; an inkless formula is
        // an empty box.
        let [x0, y0, x1, y1] = ink_canvas(&source, [0.0, -height, width.max(0.0), depth])?;
        if !fits(x1 - x0, y1 - y0) {
            return Err("formula too large".into());
        }
        if x1 - x0 <= 0.0 || y1 - y0 <= 0.0 {
            return Ok(empty(((x1 - x0) * px, (y1 - y0) * px), -y0 * px));
        }
        (reframed(&source, [x0, y0, x1, y1], px)?, -y0)
    };
    let tree = usvg::Tree::from_str(&source, svg_options()).map_err(|e| e.to_string())?;
    let size = tree.size().to_int_size();
    let (pw, ph) = (size.width().max(1), size.height().max(1));
    if pw > MAX_SIDE || ph > MAX_SIDE {
        return Err("formula too large".into());
    }
    let mut pixmap = resvg::tiny_skia::Pixmap::new(pw, ph).ok_or("formula too large")?;
    resvg::render(&tree, Default::default(), &mut pixmap.as_mut());
    let mut data = pixmap.take();
    // Premultiplied RGBA to straight BGRA, as GPUI draws.
    for px in data.as_chunks_mut::<4>().0 {
        if px[3] > 0 {
            let a = px[3] as f32 / 255.0;
            for c in &mut px[..3] {
                *c = (*c as f32 / a).round().min(255.0) as u8;
            }
        }
        px.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(pw, ph, data).ok_or("formula too large")?;
    Ok(Drawn {
        frame: image::Frame::new(buffer),
        baseline: (top * px) as f32,
    })
}

/// KaTeX's message for a parse error. katex-rs 0.3.0 drops the error a
/// macro function raises (`get_expansion` maps it to "no expansion"), so
/// KaTeX's "Multiple \tag" from `\tag@literal` (the only builtin macro
/// function that raises one) surfaces as that macro being undefined;
/// `@` is not a letter in a formula's own source, so nothing else names it.
fn katex_error(error: impl std::fmt::Display) -> String {
    let message = error.to_string();
    if message.starts_with("KaTeX parse error: Undefined control sequence: \\tag@literal") {
        "KaTeX parse error: Multiple \\tag".into()
    } else {
        message
    }
}

/// `source` (a `to_svg` picture) with its root's size and view box set to
/// `view` (ems: left, top, right, bottom) at `px` pixels an em.
fn reframed(source: &str, view: [f64; 4], px: f64) -> Result<String, String> {
    let body = source
        .find('>')
        .map(|at| &source[at + 1..])
        .ok_or("formula could not be drawn")?;
    let [x0, y0, x1, y1] = view;
    let (w, h) = (x1 - x0, y1 - y0);
    Ok(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="{x0} {y0} {w} {h}">{body}"#,
        w * px,
        h * px
    ))
}

/// The union of `bounds` (ems) and the ink of `source`, in ems.
fn ink_canvas(source: &str, bounds: [f64; 4]) -> Result<[f64; 4], String> {
    // One pixel an em: the tree's coordinates are ems.
    let probe = reframed(source, [0.0, 0.0, 1.0, 1.0], 1.0)?;
    let tree = usvg::Tree::from_str(&probe, svg_options()).map_err(|e| e.to_string())?;
    let ink = tree.root().abs_bounding_box();
    let [x0, y0, x1, y1] = bounds;
    if !tree.root().has_children() || ink.width() <= 0.0 || ink.height() <= 0.0 {
        return Ok(bounds);
    }
    Ok([
        x0.min(f64::from(ink.left())),
        y0.min(f64::from(ink.top())),
        x1.max(f64::from(ink.right())),
        y1.max(f64::from(ink.bottom())),
    ])
}

/// An empty box `size` pixels (at least one a side), its baseline
/// `baseline` pixels down.
fn empty(size: (f64, f64), baseline: f64) -> Drawn {
    let side = |v: f64| (v.round().max(1.0) as u32).min(MAX_SIDE);
    let (w, h) = (side(size.0), side(size.1));
    Drawn {
        frame: image::Frame::new(image::RgbaImage::new(w, h)),
        baseline: (baseline.max(0.0) as f32).min(h as f32),
    }
}

/// Every formula of `request` (child only).
pub fn render(request: &Request) -> Vec<Typeset> {
    let ctx = katex_native::katex::KatexContext::default();
    let mut budget = MAX_IMAGE_ALLOC_BYTES;
    request
        .formulas
        .iter()
        .map(|formula| {
            let drawn = typeset(&ctx, formula, request.px_per_em, request.color)?;
            let (w, h) = drawn.frame.buffer().dimensions();
            budget = budget
                .checked_sub(w as u64 * h as u64 * RGBA)
                .ok_or(PAST_BUDGET)?;
            Ok(drawn)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn request(formulas: &[(&str, bool)]) -> Request {
        Request {
            px_per_em: 20.0,
            color: [0, 0, 0, 255],
            formulas: formulas
                .iter()
                .map(|(tex, display)| Formula {
                    tex: tex.to_string(),
                    display: *display,
                })
                .collect(),
        }
    }

    fn inked(drawn: &Drawn) -> usize {
        drawn
            .frame
            .buffer()
            .as_raw()
            .chunks(4)
            .filter(|p| p[3] > 128)
            .count()
    }

    #[test]
    fn the_spec_formulas_are_typeset_with_their_baselines() {
        let answers = render(&request(&[
            (r"e^{i\pi} + 1 = 0", false),
            (r"a^2 + b^2 = c^2", false),
            (r"\int_0^1 x^2 \, dx = \frac{1}{3}", true),
            (
                r"\begin{pmatrix} 1 & \alpha \\ \beta & \sum_{i=1}^{n} i^2 \end{pmatrix}",
                true,
            ),
        ]));
        for (i, answer) in answers.iter().enumerate() {
            let drawn = answer.as_ref().unwrap_or_else(|e| panic!("{i}: {e}"));
            let (w, h) = drawn.frame.buffer().dimensions();
            assert!(w > 20 && h > 10, "{i}: {w}x{h}");
            assert!(drawn.baseline > 0.0 && drawn.baseline < h as f32, "{i}");
            assert!(inked(drawn) > 30, "{i}: ink");
        }
        // The display fraction stands taller than the inline formula.
        let h = |i: usize| answers[i].as_ref().unwrap().frame.buffer().height();
        assert!(h(2) > h(0));
        assert!(h(3) > h(2) / 2);
    }

    #[test]
    fn a_parse_error_is_reported_and_the_rest_still_draw() {
        let answers = render(&request(&[(r"\frac{", false), ("x", false)]));
        assert!(answers[0].is_err());
        assert!(answers[1].is_ok());
    }

    #[test]
    fn colour_and_scale_are_the_requests() {
        let red = Request {
            color: [204, 0, 0, 255],
            ..request(&[("x", false)])
        };
        let drawn = render(&red).remove(0).unwrap();
        let darkest = drawn
            .frame
            .buffer()
            .as_raw()
            .chunks(4)
            .find(|p| p[3] == 255)
            .unwrap()
            .to_vec();
        assert_eq!(darkest, [0, 0, 204, 255], "BGRA");
        let big = Request {
            px_per_em: 40.0,
            ..request(&[("x", false)])
        };
        let small = render(&request(&[("x", false)])).remove(0).unwrap();
        let large = render(&big).remove(0).unwrap();
        assert!(large.frame.buffer().height() > small.frame.buffer().height() * 3 / 2);
    }

    #[test]
    fn requests_and_answers_round_trip_within_their_bounds() {
        let r = request(&[("x", false), ("y", true)]);
        let mut out = Vec::new();
        write_request(&mut out, &r).unwrap();
        let mut input = Cursor::new(&out[8..]);
        assert_eq!(read_request(&mut input).unwrap(), r);
        let answers = render(&r);
        let mut out = Vec::new();
        write_response(&mut out, &answers).unwrap();
        let read = read_response(&mut Cursor::new(&out), 2).unwrap();
        assert_eq!(read.len(), 2);
        assert!(
            read_response(&mut Cursor::new(&out), 3).is_err(),
            "a count other than asked"
        );
        let mut long = out.clone();
        long.push(1);
        assert!(read_response(&mut Cursor::new(&long), 2).is_err());
        let mut bad = Vec::new();
        bad.extend(0f32.to_bits().to_le_bytes());
        assert!(read_request(&mut Cursor::new(bad)).is_err(), "zero scale");
        let mut many = Vec::new();
        many.extend(20f32.to_bits().to_le_bytes());
        many.extend([0, 0, 0, 255]);
        many.extend((MAX_FORMULAS as u32 + 1).to_le_bytes());
        assert!(read_request(&mut Cursor::new(many)).is_err());
    }

    /// KaTeX draws formulas whose box has no width (or a negative one) as
    /// it lays them out: the overlapping ink shows, an inkless one is an
    /// empty box. usvg refuses a zero-sized canvas, so these must not
    /// become "SVG has an invalid size".
    #[test]
    fn zero_and_negative_width_formulas_draw() {
        // `\char65536` has no KaTeX metrics (no width) and no KaTeX glyph:
        // the font's missing-glyph box shows, as a browser's fallback does.
        let inked_cases = [
            r"\rlap{x}",
            r"\mathllap{x}",
            r"\kern-1em x",
            r"a\mkern-36mu b",
            r"\char65536",
        ];
        let empty_cases = [
            r"\relax\relax",
            r"\kern-1em",
            r"\hspace{-2em}",
            r"\mkern-18mu",
        ];
        for tex in inked_cases {
            let answer = render(&request(&[(tex, false)])).remove(0);
            let drawn = answer.unwrap_or_else(|e| panic!("{tex}: {e}"));
            assert!(inked(&drawn) > 10, "{tex}: its ink shows");
            let h = drawn.frame.buffer().height() as f32;
            assert!(drawn.baseline > 0.0 && drawn.baseline <= h, "{tex}");
        }
        for tex in empty_cases {
            let answer = render(&request(&[(tex, false)])).remove(0);
            let drawn = answer.unwrap_or_else(|e| panic!("{tex}: {e}"));
            assert_eq!(inked(&drawn), 0, "{tex}: nothing to see");
            assert!(drawn.frame.buffer().width() <= 1, "{tex}: no width");
        }
    }

    /// A second `\tag` is KaTeX's own error, whichever mode.
    #[test]
    fn a_second_tag_is_katexs_multiple_tag_error() {
        for display in [true, false] {
            let answer = render(&request(&[(r"x\tag{1}\tag{2}", display)])).remove(0);
            assert_eq!(
                answer.unwrap_err(),
                "KaTeX parse error: Multiple \\tag",
                "display {display}"
            );
        }
        let one = render(&request(&[(r"x\tag{1}", false)])).remove(0);
        assert_eq!(
            one.unwrap_err(),
            "KaTeX parse error: \\tag works only in display equations"
        );
    }

    /// PV-a-R1: formulas past the request's decode budget come back as
    /// [`PAST_BUDGET`] (which the shell shows as too large to display), and
    /// those before it still draw.
    #[test]
    fn formulas_past_the_requests_budget_are_marked_past_it() {
        // 50em squares at 80px an em: 4000px a side, 64 MB each; the
        // budget (256 MB) holds four.
        let request = Request {
            px_per_em: 80.0,
            ..request(&[(r"\rule{50em}{50em}", false); 5])
        };
        let answers = render(&request);
        assert!(answers[..4].iter().all(Result::is_ok));
        assert_eq!(answers[4].as_ref().unwrap_err(), PAST_BUDGET);
    }

    #[test]
    fn runaway_macros_and_sizes_are_errors_not_hangs() {
        let answers = render(&request(&[
            (r"\def\a{\a\a}\a", false),
            (r"\rule{1000em}{1000em}", false),
        ]));
        assert!(answers[0].is_err(), "maxExpand");
        // maxSize caps the rule at 50em, which still fits the side cap at 20px/em.
        assert!(answers[1]
            .as_ref()
            .map_or(true, |d| d.frame.buffer().width() <= MAX_SIDE));
    }
}
