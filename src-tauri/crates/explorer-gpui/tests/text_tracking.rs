//! CSS `letter-spacing` in the vendored text system (backlog `PS-2`), and
//! the caret's nearest boundary at a line's end (`TILES-R3`), measured on
//! the real Linux shaper (cosmic-text, no system fonts) with the embedded
//! Inter, against what WebKit lays out for the same face and spacing.
//!
//! The WebKit numbers come from Playwright's WebKit with
//! `assets/fonts/Inter-Regular.ttf` as an `@font-face`, `white-space: pre`
//! spans measured with `getBoundingClientRect` and caret hits read with
//! `document.caretRangeFromPoint` (batch TEXT). WebKit adds the spacing
//! after every glyph with an advance, the last one included, skips
//! zero-width marks, turns optional ligatures off when the spacing is not
//! zero, and inherits an `em` spacing as the length it computed where it
//! was set (`body { font-size: 14px; letter-spacing: -0.01em }` is -0.14px
//! in 12px text too).

#![cfg(target_os = "linux")]

use std::sync::Arc;

use gpui_kit::{font, px, SharedString, TextRun, TextSystem, WindowTextSystem};

const INTER: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const FOX: &str = "The quick brown fox jumps over the lazy dog";

fn text_system() -> WindowTextSystem {
    let platform = Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts(
        "Inter",
    ));
    let system = Arc::new(TextSystem::new(platform));
    system
        .add_fonts(vec![std::borrow::Cow::Borrowed(INTER)])
        .expect("Inter loads");
    WindowTextSystem::new(system)
}

fn run(len: usize) -> TextRun {
    TextRun {
        len,
        font: font("Inter"),
        color: gpui_kit::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn width(ts: &WindowTextSystem, text: &str, size: f32, spacing: f32) -> f32 {
    f32::from(
        ts.layout_line_with_spacing(text, px(size), &[run(text.len())], None, px(spacing))
            .width,
    )
}

#[test]
fn spaced_lines_are_as_wide_as_webkit_lays_them_out() {
    let ts = text_system();
    // (size, spacing, text, WebKit unspaced, WebKit spaced)
    let cases: &[(f32, f32, &str, f32, f32)] = &[
        // The body's -0.01em of 14px, inherited by 12px text.
        (12., -0.14, FOX, 254.8652, 248.8452),
        // 140%: 12px is 16.8, the body's tracking -0.196.
        (16.8, -0.196, FOX, 356.7446, 348.3166),
        (13., -0.14, "Open Recycle Bin", 107.9419, 105.7019),
        (18.2, -0.196, "Open Recycle Bin", 151.0142, 147.8782),
        (16., 10., "abc", 27.9219, 57.9219),
        // No advance, no spacing: a combining acute, a zero-width space,
        // a zero-width joiner, a soft hyphen.
        (16., 10., "a\u{301}b", 18.7813, 38.7813),
        (16., 10., "e\u{301}", 9.3281, 19.3281),
        (16., 10., "\u{e9}", 9.3281, 19.3281),
        (16., 10., "a\u{200B}b", 18.7813, 38.7813),
        (16., 10., "a\u{200D}b", 20.297, 40.297),
        (16., 10., "a\u{AD}b", 18.7813, 38.7813),
        (16., 10., "Caf\u{e9}", 35.453, 75.453),
    ];
    for &(size, spacing, text, webkit_plain, webkit_spaced) in cases {
        let plain = width(&ts, text, size, 0.);
        let spaced = width(&ts, text, size, spacing);
        // WebKit rounds each advance to its layout unit (1/64px), so at
        // fractional sizes the shaper's line differs by up to ~0.1px.
        // (A joiner between "a" and "b" costs WebKit 1.5px of kerning that
        // cosmic-text keeps; unrelated to the spacing.)
        assert!(
            text.contains('\u{200D}') || (plain - webkit_plain).abs() < 0.15,
            "{text:?} at {size}px: {plain} for WebKit's {webkit_plain}"
        );
        // The spacing itself is exact.
        assert!(
            ((spaced - plain) - (webkit_spaced - webkit_plain)).abs() < 0.005,
            "{text:?} at {size}px, spacing {spacing}: {spaced} - {plain}, WebKit {webkit_spaced} - {webkit_plain}"
        );
    }
}

#[test]
fn the_spacing_follows_every_glyph_with_an_advance_only() {
    let ts = text_system();
    // A combining acute has no advance: two spacings, not three.
    let text = "a\u{301}b";
    let spaced = width(&ts, text, 16., 10.);
    let plain = width(&ts, text, 16., 0.);
    assert!(
        (spaced - plain - 20.).abs() < 1e-3,
        "{spaced} vs {plain}: the mark took a spacing"
    );
    // A zero-width space takes none either.
    let zw = "a\u{200B}b";
    let spaced = width(&ts, zw, 16., 10.);
    let plain = width(&ts, zw, 16., 0.);
    assert!(
        (spaced - plain - 20.).abs() < 1e-3,
        "{spaced} vs {plain}: the zero-width space took a spacing"
    );
}

#[test]
fn any_spacing_turns_optional_ligatures_off() {
    // Inter has no `liga` ligatures for Latin text (WebKit: "fi ffi fl" is
    // 32.7656px at 0 and 32.7665 at 0.0001px, its 9 spacings), so the rule
    // is checked on the features a spaced run is shaped with: the optional
    // ligatures off, everything else the run asked for kept.
    let asked = gpui_kit::FontFeatures(Arc::new(vec![
        ("calt".into(), 0),
        ("liga".into(), 1),
        ("tnum".into(), 1),
    ]));
    let spaced = asked.without_optional_ligatures();
    let list = spaced.tag_value_list();
    for tag in ["liga", "clig", "dlig", "hlig"] {
        assert_eq!(
            list.iter().filter(|(t, _)| t == tag).collect::<Vec<_>>(),
            vec![&(tag.to_string(), 0)],
            "{tag} once, off"
        );
    }
    assert!(list.contains(&("calt".into(), 0)) && list.contains(&("tnum".into(), 1)));
    let ts = text_system();
    let plain = width(&ts, "fi ffi fl", 12., 0.);
    let spaced = width(&ts, "fi ffi fl", 12., 0.0001);
    assert!((plain - 32.7656).abs() < 0.05, "unspaced {plain}");
    assert!((spaced - 32.7665).abs() < 0.05, "spaced {spaced}");
}

#[test]
fn carets_and_hits_use_the_spaced_positions() {
    let ts = text_system();
    let line =
        ts.shape_line_with_spacing(SharedString::from("abc"), px(16.), &[run(3)], None, px(10.));
    // WebKit's caret x for offsets 0..3 (snapped to its layout units).
    for (ix, webkit) in [(0, 0.), (1, 18.73), (2, 38.27), (3, 57.92)] {
        let x = f32::from(line.x_for_index(ix));
        assert!(
            (x - webkit).abs() < 1.0,
            "caret {ix} at {x}, WebKit {webkit}"
        );
    }
    // WebKit's hit per whole pixel from 0 to 57: the boundary is the
    // midpoint of a glyph and its spacing.
    let webkit = "000000000011111111111111111112222222222222222222233333333333";
    for (x, want) in webkit.chars().enumerate() {
        let want = want.to_digit(10).unwrap() as usize;
        let got = line.closest_index_for_x(px(x as f32));
        // Skip the pixel that straddles a midpoint.
        let next = webkit.chars().nth(x + 1).and_then(|c| c.to_digit(10));
        let prev = x
            .checked_sub(1)
            .and_then(|p| webkit.chars().nth(p))
            .and_then(|c| c.to_digit(10));
        if next.is_some_and(|n| n as usize != want) || prev.is_some_and(|p| p as usize != want) {
            continue;
        }
        assert_eq!(got, want, "a press at x={x} puts the caret at {got}");
    }
}

#[test]
fn a_press_left_of_the_last_glyphs_middle_lands_before_it() {
    let ts = text_system();
    for spacing in [0., -0.196, 10.] {
        let line = ts.shape_line_with_spacing(
            SharedString::from("Report.md"),
            px(18.2),
            &[run(9)],
            None,
            px(spacing),
        );
        let start = f32::from(line.x_for_index(8));
        let end = f32::from(line.width);
        let mid = (start + end) / 2.;
        assert_eq!(
            line.closest_index_for_x(px(mid - 0.5)),
            8,
            "spacing {spacing}: left half of the last glyph"
        );
        assert_eq!(
            line.closest_index_for_x(px(mid + 0.5)),
            9,
            "spacing {spacing}: right half of the last glyph"
        );
        assert_eq!(line.closest_index_for_x(px(end + 20.)), 9);
    }
    // One glyph, as before.
    let one = ts.shape_line(SharedString::from("W"), px(16.), &[run(1)], None);
    let w = f32::from(one.width);
    assert_eq!(one.closest_index_for_x(px(w * 0.4)), 0);
    assert_eq!(one.closest_index_for_x(px(w * 0.6)), 1);
    // An empty line.
    let empty = ts.shape_line(SharedString::default(), px(16.), &[], None);
    assert_eq!(empty.closest_index_for_x(px(5.)), 0);
}

#[test]
fn a_press_never_splits_a_base_from_its_combining_mark() {
    // "ax́" (x, U+0301; Inter has no precomposed x-acute, so the shaper
    // places the mark glyph 2.8px into the x): the mark shares the x's
    // cluster, so it is no caret stop. Every press lands on 0, 1 (before
    // the x) or 4 (the end), and the x's halves split at its middle.
    let ts = text_system();
    for spacing in [0., -0.196, 10.] {
        let text = "ax\u{301}";
        let line = ts.shape_line_with_spacing(
            SharedString::from(text),
            px(18.2),
            &[run(text.len())],
            None,
            px(spacing),
        );
        let x_start = f32::from(line.x_for_index(1));
        let end = f32::from(line.width);
        let mut x = 0.;
        while x <= end + 2. {
            let at = line.closest_index_for_x(px(x));
            assert!(
                [0, 1, text.len()].contains(&at),
                "spacing {spacing}: a press at {x} put the caret at {at}"
            );
            x += 0.25;
        }
        let quarter = |f: f32| line.closest_index_for_x(px(x_start + (end - x_start) * f));
        assert_eq!(quarter(0.4), 1, "spacing {spacing}: left of the x's middle");
        assert_eq!(quarter(0.6), text.len(), "spacing {spacing}: right of it");
    }
}

#[test]
fn wrap_points_count_the_spacing() {
    let ts = text_system();
    let text = "Open Recycle Bin";
    let lines = |spacing: f32| {
        ts.shape_text_with_spacing(
            SharedString::from(text),
            px(13.),
            &[run(text.len())],
            Some(px(106.8)),
            None,
            px(spacing),
            gpui_kit::WordBreak::Normal,
        )
        .unwrap()
    };
    // 107.94px unspaced wraps in 106.8px; 105.70px with the body's
    // tracking fits (WebKit draws one line in a 106.8px box).
    assert_eq!(lines(0.)[0].wrap_boundaries().len(), 1);
    let spaced = lines(-0.14);
    assert_eq!(spaced[0].wrap_boundaries().len(), 0);
    assert!((f32::from(spaced[0].width()) - 105.7019).abs() < 0.05);
}

#[test]
fn the_line_wrapper_counts_the_spacing() {
    // Markdown paragraphs with inline code wrap through `LineWrapper`
    // before they are shaped; its character widths carry the spacing too.
    let ts = text_system();
    let text = "Open Recycle Bin";
    let breaks = |spacing: f32| {
        let mut wrapper = ts.line_wrapper(font("Inter"), px(13.));
        wrapper.set_letter_spacing(px(spacing));
        let fragments = [gpui_kit::LineFragment::text(text)];
        wrapper
            .wrap_line(&fragments, px(106.8), gpui_kit::IndentAdjustment::NoIndent)
            .count()
    };
    assert_eq!(breaks(0.), 1, "107.94px unspaced wraps");
    assert_eq!(breaks(-0.14), 0, "105.70px spaced fits");
}

#[test]
fn truncation_measures_spaced_characters() {
    let ts = text_system();
    let text = SharedString::from(FOX);
    // Room for the spaced line but not the unspaced one.
    let room = px(250.);
    let truncated = |spacing: f32| {
        let mut wrapper = ts.line_wrapper(font("Inter"), px(12.));
        wrapper.set_letter_spacing(px(spacing));
        wrapper
            .truncate_line(
                text.clone(),
                room,
                "…",
                &[run(text.len())],
                gpui_kit::TruncateFrom::End,
            )
            .0
    };
    let plain = truncated(0.);
    assert!(plain.ends_with('…'), "unspaced: {plain}");
    // The shaped truncation (with its spaced ellipsis) fits the room.
    let shaped = |t: &SharedString, spacing: f32| width(&ts, t, 12., spacing);
    assert!(shaped(&plain, 0.) <= f32::from(room), "{plain}");
    let wide = truncated(2.);
    assert!(wide.len() < plain.len(), "+2px truncates earlier: {wide}");
    assert!(shaped(&wide, 2.) <= f32::from(room) + 0.5, "{wide}");
}

/// PX6-N3 (`quick-open` of parity run 2026-12-13): `text-overflow: ellipsis`
/// keeps the longest prefix whose painted (kerned) width plus the ellipsis
/// fits. The per-character sum `truncate_line` uses has no kerning, so it
/// cut "somewhere" to "somewher" where WebKit kept the last glyph.
#[test]
fn truncation_keeps_the_longest_prefix_that_fits_when_shaped() {
    let ts = text_system();
    let text = SharedString::from(
        "AVATAR Wavering Yo-Yo Tavern: To Try Typography with Tawny Wax Waves, Value Vary",
    );
    let (size, spacing) = (14., -0.14);
    let shaped = |t: &str| width(&ts, t, size, spacing);
    let mut checked = 0;
    for room in [180., 215., 260., 301., 337.] {
        let room_px = px(room);
        let per_char = {
            let mut wrapper = ts.line_wrapper(font("Inter"), px(size));
            wrapper.set_letter_spacing(px(spacing));
            wrapper
                .truncate_line(
                    text.clone(),
                    room_px,
                    "…",
                    &[run(text.len())],
                    gpui_kit::TruncateFrom::End,
                )
                .0
        };
        let kept = {
            let mut wrapper = ts.line_wrapper(font("Inter"), px(size));
            wrapper.set_letter_spacing(px(spacing));
            wrapper
                .truncate_line_shaped(
                    text.clone(),
                    room_px,
                    "…",
                    &[run(text.len())],
                    &ts.layout_line_with_spacing(
                        &text,
                        px(size),
                        &[run(text.len())],
                        None,
                        px(spacing),
                    ),
                )
                .0
        };
        assert!(
            kept.ends_with('…') && shaped(&kept) <= room,
            "{kept} in {room}"
        );
        assert!(kept.len() >= per_char.len(), "{kept} vs {per_char}");
        // Keeping two more characters would overflow the room. (One more may
        // still fit: the cut is a single shaping of the whole line, which
        // cannot see the kerning between the last kept glyph and the ellipsis.)
        let body = kept.trim_end_matches('…');
        let next = |from: usize| {
            text[from..]
                .char_indices()
                .find(|(_, c)| !(c.is_whitespace() || c.is_ascii_punctuation()))
                .map(|(i, c)| from + i + c.len_utf8())
                .expect("a longer text")
        };
        let longer = format!("{}…", &text[..next(next(body.len()))]);
        assert!(shaped(&longer) > room, "{longer} also fits in {room}");
        checked += 1;
        if kept.len() > per_char.len() {
            checked += 100;
        }
    }
    assert!(
        checked > 100,
        "kerning let at least one room keep a glyph more"
    );
}

/// PIX-3(i): `text-overflow: ellipsis` cuts at the last glyph that fits, so
/// "An even" in a room for "An " keeps the space: "An …", not "An…".
#[test]
fn truncation_keeps_the_space_before_the_ellipsis() {
    let ts = text_system();
    let text = SharedString::from("An even longer folder name");
    let (size, spacing) = (13., 0.);
    let room = px(width(&ts, "An …", size, spacing) + 0.5);
    let mut wrapper = ts.line_wrapper(font("Inter"), px(size));
    let kept = wrapper
        .truncate_line_shaped(
            text.clone(),
            room,
            "…",
            &[run(text.len())],
            &ts.layout_line_with_spacing(&text, px(size), &[run(text.len())], None, px(spacing)),
        )
        .0;
    assert_eq!(kept, "An …");
}

/// CSS hangs the space at a line's end: it never pushes the word before it
/// down. Both at 140% (12px is 16.8, the body's tracking -0.196), from
/// parity run 2026-12-13-093229 (PIX-1213b):
///
/// - Report Issue's footnote (PX6-N4, `report-field-focused`) in the
///   WebView's 590px box (text x500, field edge x1089) ends its first line
///   "2 MiB each and"; GPUI counted the space after "and" and moved it down.
/// - AI Organize's description (PX5-N1, `placeholder-plugins-dialog`) in
///   its 798.6px column (text x353, the switch at x1174 less the row's 16px
///   gap) ends its first line "filename, candidate".
#[test]
fn a_space_at_a_lines_end_hangs_as_in_css() {
    let ts = text_system();
    let (size, spacing) = (16.8, -0.196);
    let cases = [
        (
            "PNG, JPEG, GIF, MP4, WebM, or MOV. Up to 3 attachments, 2 MiB each and 3 MiB total. Use short clips or lower-quality recordings. Failed attachments can be retried until this window closes.",
            590.,
            "3 MiB",
        ),
        (
            "AI-suggested destinations \u{2014} right-click a file and pick where it belongs. Sends the filename, candidate folder paths (and, for text files, a short content preview) to Gemini only when you invoke the action.",
            798.6,
            "folder",
        ),
    ];
    for (text, room, second) in cases {
        // The box sits between the first line with and without its space.
        let head = text.find(&format!(" {second}")).unwrap();
        assert!(width(&ts, &text[..head], size, spacing) < room);
        assert!(width(&ts, &text[..head + 1], size, spacing) > room);
        let lines = ts
            .shape_text_with_spacing(
                SharedString::from(text),
                px(size),
                &[run(text.len())],
                Some(px(room)),
                None,
                px(spacing),
                gpui_kit::WordBreak::Normal,
            )
            .unwrap();
        let line = &lines[0];
        let first = line.wrap_boundaries()[0];
        let glyph = line.unwrapped_layout.runs[first.run_ix].glyphs[first.glyph_ix].index;
        assert!(
            text[glyph..].starts_with(second),
            "the second line starts at {:?}",
            &text[glyph..]
        );
    }
}

/// PIX-4(c), `git-graph-narrow` of parity run 2026-12-14-125409: WebKit
/// never breaks after a `/` or a `|` (headless WPE, a 1px-wide box:
/// `feature/thumbnails`, `path/to/file` and `a|b` stay whole, `x-y-z`
/// and `foo?bar` break after the hyphen and the question mark). GPUI's
/// UAX #14 segmenter wrapped the detail's "Merge branch
/// 'feature/thumbnails'" after the slash.
#[test]
fn lines_break_where_webkit_breaks_them_not_after_a_slash() {
    let ts = text_system();
    let size = 16.8;
    let wrapped = |text: &str, room: f32| -> Vec<String> {
        let lines = ts
            .shape_text_with_spacing(
                SharedString::from(text.to_string()),
                px(size),
                &[run(text.len())],
                Some(px(room)),
                None,
                px(0.),
                gpui_kit::WordBreak::Normal,
            )
            .unwrap();
        let line = &lines[0];
        let mut starts = vec![0];
        starts.extend(
            line.wrap_boundaries()
                .iter()
                .map(|b| line.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix].index),
        );
        starts.push(text.len());
        starts
            .windows(2)
            .map(|w| text[w[0]..w[1]].to_string())
            .collect()
    };
    let text = "Merge branch 'feature/thumbnails'";
    let room = width(&ts, "Merge branch 'feature/", size, 0.) + 2.;
    assert_eq!(
        wrapped(text, room),
        ["Merge branch ", "'feature/thumbnails'"]
    );
    // A box that holds the head up to the mark but not the next word.
    let room = |head: &str| width(&ts, head, size, 0.) + 2.;
    assert_eq!(wrapped("Merge a|b", room("Merge a|")), ["Merge ", "a|b"]);
    assert_eq!(wrapped("Merge x-y", room("Merge x-")), ["Merge x-", "y"]);
    assert_eq!(
        wrapped("Merge foo?bar", room("Merge foo?")),
        ["Merge foo?", "bar"]
    );
}

/// F5: the hanging space takes no part in a row's alignment or decoration.
/// Centred text in a box that the first row fits only without its trailing
/// space (as CSS's `text-align: center` hangs that space past the row) is
/// painted inside its box: the row's underline starts and ends within it.
#[test]
fn a_centred_wrapped_row_stays_inside_its_box() {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        div, prelude::*, Context, HighlightStyle, StyledText, TestAppContext, UnderlineStyle,
        Window,
    };
    struct Centred {
        room: f32,
    }
    impl Render for Centred {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let underline = HighlightStyle {
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                ..Default::default()
            };
            div().pl(px(LEFT)).child(
                div()
                    .w(px(self.room))
                    .font_family("Inter")
                    .text_size(px(SIZE))
                    .text_center()
                    .child(StyledText::new(FOX).with_highlights([(0..FOX.len(), underline)])),
            )
        }
    }
    const LEFT: f32 = 20.;
    const SIZE: f32 = 16.;
    let ts = text_system();
    let head = "The quick brown fox";
    let (bare, spaced) = (
        width(&ts, head, SIZE, 0.),
        width(&ts, &format!("{head} "), SIZE, 0.),
    );
    let room = (bare + spaced) / 2.;
    let platform = Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts(
        "Inter",
    ));
    let cx = &mut TestAppContext::build_with_text_system(
        gpui_kit::TestDispatcher::new(0),
        None,
        platform,
    );
    cx.text_system()
        .add_fonts(vec![std::borrow::Cow::Borrowed(INTER)])
        .unwrap();
    let (_, vcx) = cx.add_window_view(|_, _| Centred { room });
    let (underlines, scale) = vcx.update(|w, cx| {
        w.render_frame(cx);
        (w.painted_underlines(), w.scale_factor())
    });
    let rows: Vec<(f32, f32)> = underlines
        .iter()
        .map(|u| {
            let b = u.bounds;
            (
                b.origin.x.0 / scale,
                (b.origin.x.0 + b.size.width.0) / scale,
            )
        })
        .collect();
    assert!(rows.len() >= 2, "the text wraps: {rows:?}");
    let (left, right) = rows[0];
    assert!(
        left >= LEFT - 0.01 && right <= LEFT + room + 0.01,
        "the first row {left}..{right} lies in its box {LEFT}..{}",
        LEFT + room
    );
    // Centred on what it draws, the space left out (to the device pixel
    // the underline snaps to).
    assert!(
        ((left - LEFT) - (LEFT + room - right)).abs() < 0.5,
        "the row {left}..{right} is centred in {LEFT}..{}",
        LEFT + room
    );
}

/// PIX-4(d): the code preview's `word-break: break-all`. Under it a line
/// fills to its box and breaks inside a word, where `normal` breaks at the
/// last space. Punctuation keeps its rules: Playwright's WebKit, probed
/// over every pair of printable ASCII characters in a `pre-wrap` box, never
/// starts a line with `)`, `,` or `.` (`foo(ba|r)baz`, `aaa|a,bbbb`) nor
/// breaks between `<` and `(` (`fn main() -> Result<(), ...` at ten columns
/// is `-> Result` then `<(), Box<d`), but breaks before any letter, digit
/// and `$+-<=>\^_|~` and the backtick, after whatever precedes them.
#[test]
fn break_all_fills_the_line_and_breaks_where_webkit_does() {
    let ts = text_system();
    let size = 16.8;
    let first_line = |text: &str, room: f32, word_break: gpui_kit::WordBreak| -> String {
        let lines = ts
            .shape_text_with_spacing(
                SharedString::from(text.to_string()),
                px(size),
                &[run(text.len())],
                Some(px(room)),
                None,
                px(0.),
                word_break,
            )
            .unwrap();
        let line = &lines[0];
        let end = line.wrap_boundaries().first().map_or(text.len(), |b| {
            line.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix].index
        });
        text[..end].to_string()
    };
    // A box that holds `head` and a hair more, never the next character.
    let room = |head: &str| width(&ts, head, size, 0.) + 0.5;
    use gpui_kit::WordBreak::{BreakAll, Normal};
    let text = "let compute_something = 1;";
    assert_eq!(first_line(text, room("let compute_some"), Normal), "let ");
    assert_eq!(
        first_line(text, room("let compute_some"), BreakAll),
        "let compute_some"
    );
    assert_eq!(
        first_line("foo(bar)baz", room("foo(bar"), BreakAll),
        "foo(ba"
    );
    assert_eq!(first_line("aaaa,bbbb", room("aaaa"), BreakAll), "aaa");
    assert_eq!(first_line("x<(y)", room("x<"), BreakAll), "x");
    assert_eq!(first_line("a.b(c", room("a.b("), BreakAll), "a.b(");
    assert_eq!(first_line("(abc", room("(a"), BreakAll), "(a");
    assert_eq!(first_line("a==b", room("a="), BreakAll), "a=");
    assert_eq!(
        first_line("-> Result<(), Box", room("-> Result<"), BreakAll),
        "-> Result"
    );
}
