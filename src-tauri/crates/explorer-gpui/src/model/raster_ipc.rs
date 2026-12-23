//! The wire between the shell and its out-of-process helper
//! (`model::svg_raster`), one shape for every kind of document. A message
//! is a length-prefixed JSON head followed by raw bytes: a request's
//! document, or an answer's BGRA frames, whose sizes its head lists.
//!
//! Both ends are one binary, so the format has no version of its own. The
//! child has read a hostile file, so the shell trusts nothing it answers:
//! every length is checked against its cap before anything is allocated for
//! it, every frame's size before its pixels are read, and nothing may
//! follow the last one. What a head's values mean is checked by its kind
//! ([`read_answer`]'s `valid`).

use std::io::{self, Read, Write};

use explorer_platform::thumbnails::MAX_IMAGE_ALLOC_BYTES;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::domain::image_budget::RGBA;

/// The longest JSON head. The largest within its kind's own bounds, math's
/// full batch of formulas with every character escaped, is under it.
const MAX_HEAD_BYTES: u64 = 16 * 1024 * 1024;

/// The longest error message an answer carries.
pub const MAX_MESSAGE: usize = 256;

/// The message does not follow the protocol (garbage, a short frame, a
/// frame past the budget).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed;

/// What the child made of a document: its kind's head and the frames drawn,
/// or why there is none.
pub type Answer<H> = Result<(H, Vec<image::Frame>), String>;

/// An answer's head: its kind's own, and the size of each frame after it.
#[derive(Serialize, Deserialize)]
struct Head<H> {
    body: Result<H, String>,
    frames: Vec<(u32, u32)>,
}

/// `text` cut to at most `cap` bytes on a character boundary.
pub fn cut(text: &str, cap: usize) -> &str {
    &text[..text.floor_char_boundary(cap)]
}

fn write_sized(out: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    out.write_all(&(bytes.len() as u64).to_le_bytes())?;
    out.write_all(bytes)
}

/// Length-prefixed bytes, refused past `cap` before any is read.
pub fn read_sized(input: &mut dyn Read, cap: u64) -> Result<Vec<u8>, Malformed> {
    let mut len = [0; 8];
    input.read_exact(&mut len).map_err(|_| Malformed)?;
    let len = u64::from_le_bytes(len);
    if len > cap {
        return Err(Malformed);
    }
    read_exactly(input, len)
}

/// `len` bytes; the caller has checked `len`.
fn read_exactly(input: &mut dyn Read, len: u64) -> Result<Vec<u8>, Malformed> {
    let mut bytes = vec![0; len as usize];
    input.read_exact(&mut bytes).map_err(|_| Malformed)?;
    Ok(bytes)
}

pub fn read_head<H: DeserializeOwned>(input: &mut dyn Read) -> Result<H, Malformed> {
    serde_json::from_slice(&read_sized(input, MAX_HEAD_BYTES)?).map_err(|_| Malformed)
}

pub fn write_request(
    out: &mut dyn Write,
    head: &impl Serialize,
    document: &[u8],
) -> io::Result<()> {
    write_sized(out, &serde_json::to_vec(head)?)?;
    write_sized(out, document)?;
    out.flush()
}

pub fn write_answer(out: &mut dyn Write, answer: Answer<impl Serialize>) -> io::Result<()> {
    let (body, frames) = match answer {
        Ok((head, frames)) => (Ok(head), frames),
        Err(message) => (Err(cut(&message, MAX_MESSAGE).to_string()), Vec::new()),
    };
    let sizes = frames.iter().map(|f| f.buffer().dimensions()).collect();
    write_sized(
        out,
        &serde_json::to_vec(&Head {
            body,
            frames: sizes,
        })?,
    )?;
    for frame in &frames {
        out.write_all(frame.buffer().as_raw())?;
    }
    out.flush()
}

/// The answer on `input`. Refused before any pixel is read: a frame of no
/// area or past `side` a side, frames past the decode budget together, and
/// a head that `valid`, given it and the frames' sizes, does not accept.
/// Refused after: a short frame, or bytes past the last.
pub fn read_answer<H: DeserializeOwned>(
    input: &mut dyn Read,
    side: u32,
    valid: impl FnOnce(&H, &[(u32, u32)]) -> bool,
) -> Result<Answer<H>, Malformed> {
    let Head { body, frames } = read_head::<Head<H>>(input)?;
    let mut budget = MAX_IMAGE_ALLOC_BYTES;
    for &(w, h) in &frames {
        if !(1..=side).contains(&w) || !(1..=side).contains(&h) {
            return Err(Malformed);
        }
        budget = budget.checked_sub(frame_bytes((w, h))).ok_or(Malformed)?;
    }
    let accepted = match &body {
        Ok(head) => valid(head, &frames),
        Err(message) => message.len() <= MAX_MESSAGE && frames.is_empty(),
    };
    if !accepted {
        return Err(Malformed);
    }
    let frames = frames
        .into_iter()
        .map(|(w, h)| {
            let pixels = read_exactly(input, frame_bytes((w, h)))?;
            let buffer = image::RgbaImage::from_raw(w, h, pixels).ok_or(Malformed)?;
            Ok(image::Frame::new(buffer))
        })
        .collect::<Result<_, _>>()?;
    match input.read(&mut [0]) {
        Ok(0) => Ok(body.map(|head| (head, frames))),
        _ => Err(Malformed),
    }
}

/// The bytes a frame of `size` pixels takes.
pub fn frame_bytes((w, h): (u32, u32)) -> u64 {
    u64::from(w) * u64::from(h) * RGBA
}

/// The frame of `w` by `h` premultiplied RGBA `pixels`: straight BGRA, as
/// GPUI draws. `None` when they are not that many.
pub fn bgra_frame(w: u32, h: u32, mut pixels: Vec<u8>) -> Option<image::Frame> {
    for px in pixels.as_chunks_mut::<4>().0 {
        if px[3] > 0 && px[3] < 255 {
            let a = px[3] as f32 / 255.0;
            for c in &mut px[..3] {
                *c = (*c as f32 / a).round().min(255.0) as u8;
            }
        }
        px.swap(0, 2);
    }
    image::RgbaImage::from_raw(w, h, pixels).map(image::Frame::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// The bytes of an answer with `head` as its JSON, then `pixels`.
    fn raw(head: &str, pixels: usize) -> Vec<u8> {
        let mut out = Vec::new();
        write_sized(&mut out, head.as_bytes()).unwrap();
        out.resize(out.len() + pixels, 7);
        out
    }

    fn read(bytes: &[u8]) -> Result<Answer<u8>, Malformed> {
        read_answer(&mut Cursor::new(bytes), 8192, |_, _| true)
    }

    #[test]
    fn a_length_past_its_cap_is_refused_before_it_is_read() {
        // Nothing follows the length: reading (or allocating) by it fails
        // otherwise than by the cap only for the lengths within it.
        for len in [MAX_HEAD_BYTES + 1, u64::MAX] {
            let mut input = Cursor::new(len.to_le_bytes().to_vec());
            assert_eq!(read_sized(&mut input, MAX_HEAD_BYTES), Err(Malformed));
        }
        let mut out = Vec::new();
        write_sized(&mut out, b"four").unwrap();
        assert_eq!(read_sized(&mut Cursor::new(&out), 4).unwrap(), b"four");
        assert_eq!(read_sized(&mut Cursor::new(&out), 3), Err(Malformed));
        assert!(read(&[0xAB; 64]).is_err(), "garbage");
        assert!(read(b"").is_err(), "nothing");
    }

    #[test]
    fn frames_are_bounded_before_their_pixels_are_read() {
        let sized = |frames: &str| raw(&format!(r#"{{"body":{{"Ok":1}},"frames":{frames}}}"#), 16);
        assert_eq!(read(&sized("[[2,2]]")).unwrap().unwrap().1.len(), 1);
        for refused in [
            "[[0,2]]",
            "[[2,0]]",
            "[[8193,1]]",
            "[[1,8193]]",
            "[[4294967295,4294967295]]",
            "[[-1,2]]",
            // Each within the budget, not together.
            "[[8192,8192],[1,1]]",
            // Fewer pixels than it claims, and more.
            "[[2,3]]",
            "[[2,1]]",
        ] {
            assert!(read(&sized(refused)).is_err(), "{refused}");
        }
    }

    #[test]
    fn a_head_its_kind_refuses_stops_before_the_pixels() {
        let bytes = raw(r#"{"body":{"Ok":1},"frames":[[2,2]]}"#, 16);
        let mut input = Cursor::new(&bytes);
        assert!(read_answer::<u8>(&mut input, 8, |_, _| false).is_err());
        assert_eq!(input.position(), bytes.len() as u64 - 16);
    }

    #[test]
    fn an_error_is_its_message_alone_within_its_length() {
        let mut out = Vec::new();
        write_answer(&mut out, Answer::<u8>::Err("é".repeat(1000))).unwrap();
        assert_eq!(
            read(&out).unwrap().err().unwrap(),
            "é".repeat(MAX_MESSAGE / 2)
        );
        let long = format!(
            r#"{{"body":{{"Err":"{}"}},"frames":[]}}"#,
            "x".repeat(MAX_MESSAGE + 1)
        );
        assert!(read(&raw(&long, 0)).is_err());
        assert!(read(&raw(r#"{"body":{"Err":"x"},"frames":[[1,1]]}"#, 4)).is_err());
    }

    #[test]
    fn premultiplied_pixels_become_straight_bgra() {
        let frame = bgra_frame(3, 1, vec![10, 20, 30, 255, 50, 0, 100, 128, 0, 0, 0, 0]).unwrap();
        assert_eq!(
            frame.buffer().as_raw()[..],
            [30, 20, 10, 255, 199, 0, 100, 128, 0, 0, 0, 0]
        );
        assert!(bgra_frame(2, 1, vec![0; 4]).is_none());
    }
}
