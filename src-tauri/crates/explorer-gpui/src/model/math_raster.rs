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
use crate::model::svg_worker::Exchange;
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

impl Request {
    /// What the debug build's test faults read (`svg_raster::fault`).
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
        .map_err(|e| e.to_string())?;
    // A tag (`\tag`) is drawn after the formula, not against the pane's
    // edge: the pane places the whole picture.
    let css = format!(
        "rgba({},{},{},{})",
        color[0],
        color[1],
        color[2],
        f64::from(color[3]) / 255.0
    );
    let total = |em: f64| em * f64::from(px_per_em);
    let (w, h) = (
        total(layout.width + layout.tag.as_ref().map_or(0.0, |t| 1.0 + t.width)),
        total(layout.height + layout.depth),
    );
    if !(w.is_finite() && h.is_finite()) || w > f64::from(MAX_SIDE) || h > f64::from(MAX_SIDE) {
        return Err("formula too large".into());
    }
    let source = katex_native::svg::to_svg(&layout, f64::from(px_per_em), &css);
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
        baseline: (layout.height * f64::from(px_per_em)) as f32,
    })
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
                .ok_or("past the document's math budget")?;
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
