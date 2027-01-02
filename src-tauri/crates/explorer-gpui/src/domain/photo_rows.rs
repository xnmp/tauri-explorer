//! The Images view's layout (#2467): the folders as a row of tiles as high
//! as a photo (#2509), then the photos in their own proportions, in rows
//! that fill the width. Sorted by date they sit under day headings,
//! and days too short for a row share one; sorted otherwise they run on as
//! a wall. All in design pixels, from the top left of the scrolled content.

use chrono::{Datelike as _, NaiveDate};
use std::ops::Range;

use crate::domain::file_view::{Rect, Spots};

/// Between two photos, each way.
const GAP: f32 = 4.0;
/// A day's heading, above its photos.
pub const HEADING: f32 = 32.0;
/// Under a day's photos.
const AFTER_DAY: f32 = 12.0;
/// Between two days that share a row.
const BETWEEN_DAYS: f32 = 18.0;
/// The least width a day that shares a row takes, for its heading to fit.
const DAY_WIDTH: f32 = 96.0;
/// A row may be this much wider than the width before it is broken in two
/// (its photos then shrink to fit).
const SQUEEZE: f32 = 1.12;
/// A last row, or one of short days, is stretched to the width only when
/// that makes its photos no taller than this.
const STRETCH: f32 = 1.35;
/// A folder's width over its height: at least, and as wide as it gets.
const FOLDER_RATIOS: (f32, f32) = (0.9, 1.32);
/// The button under the folders that shows one row of them again.
const FEWER: f32 = 32.0;
/// The proportions (width over height) a photo is drawn in: one past them,
/// a panorama or a screenshot of a whole page, is cropped.
const RATIOS: (f32, f32) = (0.4, 4.0);
/// Rows of small pictures are no lower than this, unless rows are to be: a
/// picture lower still stands in the middle of its place.
const LEAST_HEIGHT: f32 = 64.0;
/// Those of a photo whose size is not known.
const UNKNOWN_RATIO: f32 = 1.5;

/// The proportions a photo of `size` is drawn in.
pub fn ratio(size: Option<(u32, u32)>) -> f32 {
    match size {
        Some((width, height)) if width > 0 && height > 0 => {
            (width as f32 / height as f32).clamp(RATIOS.0, RATIOS.1)
        }
        _ => UNKNOWN_RATIO,
    }
}

/// The tallest a photo of `size` is drawn: at its own size, one of its pixels
/// for one of the design's, as the preview shows it (#2592).
pub fn own_height(size: Option<(u32, u32)>) -> f32 {
    match size {
        // An icon tells its proportions alone, as 1 by 1.
        Some((width, height)) if width > 0 && height > 0 && (width, height) != (1, 1) => {
            (height as f32).min(width as f32 / ratio(size))
        }
        _ => f32::INFINITY,
    }
}

/// The height rows are kept near in a pane `width` wide: as high as `wanted`,
/// but two wide photos (16:9) fit side by side (#2668).
pub fn row_height(wanted: f32, width: f32) -> f32 {
    let two = (width - GAP) / 2.0 * 9.0 / 16.0;
    wanted.min(two.max(LEAST_HEIGHT))
}

/// The day of a time in local seconds since 1970, for a real one.
pub fn day_of(local_seconds: i64) -> Option<NaiveDate> {
    Some(chrono::DateTime::from_timestamp(local_seconds, 0)?.date_naive())
}

/// How a day's heading names it.
pub fn day_label(day: Option<NaiveDate>, today: NaiveDate) -> String {
    let Some(day) = day else {
        return "No date".into();
    };
    match (today - day).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ if day.year() == today.year() => day.format("%a, %-d %b").to_string(),
        _ => day.format("%a, %-d %b %Y").to_string(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Photo {
    pub path: String,
    /// [`ratio`] of its size.
    pub ratio: f32,
    pub size: Option<(u32, u32)>,
    pub day: Option<NaiveDate>,
}

impl Photo {
    /// The size its picture is drawn at in a `width` by `height` place:
    /// filling it, but never larger than the picture is.
    pub fn picture(&self, (width, height): (f32, f32)) -> (f32, f32) {
        let scale = (own_height(self.size) / height).min(1.0);
        (width * scale, height * scale)
    }

    /// The longer side of the whole picture where what shows of it is drawn
    /// `width` by `height`.
    pub fn longer_side(&self, (width, height): (f32, f32)) -> f32 {
        let whole = self.size.map_or(0.0, |(w, h)| {
            w.max(h) as f32 * height / own_height(self.size)
        });
        whole.max(width).max(height)
    }
}

/// How high a row of `photos` may be: as the tallest of them is itself.
fn most_height<'a>(photos: impl IntoIterator<Item = &'a Photo>, frame: &Frame) -> f32 {
    (photos.into_iter())
        .map(|photo| own_height(photo.size))
        .fold(LEAST_HEIGHT.min(frame.row_height), f32::max)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// The content's left edge and top.
    pub left: f32,
    pub top: f32,
    pub width: f32,
    /// The height rows are kept near.
    pub row_height: f32,
    /// Every folder is shown, not one row of them.
    pub all_folders: bool,
    /// Under day headings, or as a wall.
    pub days: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    pub day: Option<NaiveDate>,
    /// The day's photos, as they are listed: after the folders.
    pub photos: Range<usize>,
    pub rect: Rect,
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub spots: Spots,
    pub headings: Vec<Heading>,
    pub more: Option<More>,
    /// Where the last photo (and what follows it) ends.
    pub bottom: f32,
}

/// The folders past one row.
#[derive(Debug, Clone, PartialEq)]
pub struct More {
    /// Where they are listed.
    pub past: Range<usize>,
    /// Whether they are shown, over a button at `rect` to hide them again,
    /// or behind one tile there, which is the spot of each.
    pub shown: bool,
    pub rect: Rect,
}

impl Layout {
    /// Lays `folders` and then `photos` out in their order. Photos of one day that are not
    /// together make several headings, so days want a date order.
    pub fn build(folders: &[String], photos: &[Photo], frame: Frame) -> Self {
        let mut build = Build {
            photos,
            listed_from: folders.len(),
            frame,
            y: frame.top,
            rects: Vec::with_capacity(folders.len() + photos.len()),
            headings: Vec::new(),
            more: None,
        };
        build.folders(folders.len());
        if frame.days {
            build.days();
        } else {
            build.rows(0..photos.len());
        }
        let mut spots = Spots::default();
        let paths = folders.iter().chain(photos.iter().map(|p| &p.path));
        for (path, rect) in paths.zip(&build.rects) {
            spots.push(path, *rect);
        }
        Self {
            spots,
            headings: build.headings,
            more: build.more,
            bottom: build.y,
        }
    }

    /// The heading the entry at `at` is under, if any: folders have none.
    pub fn heading_of(&self, at: usize) -> Option<&Heading> {
        let i = self.headings.partition_point(|h| h.photos.end <= at);
        self.headings.get(i).filter(|h| h.photos.contains(&at))
    }

    /// The headings that show between `y0` and `y1`.
    pub fn headings_between(&self, y0: f32, y1: f32) -> Range<usize> {
        let from = (self.headings).partition_point(|h| h.rect.y + h.rect.height < y0);
        from..self.headings.partition_point(|h| h.rect.y <= y1).max(from)
    }
}

struct Build<'a> {
    photos: &'a [Photo],
    /// Where the first photo is listed.
    listed_from: usize,
    frame: Frame,
    y: f32,
    rects: Vec<Rect>,
    headings: Vec<Heading>,
    more: Option<More>,
}

impl Build<'_> {
    /// Equal tiles, at least two to a row. Past one row they wait behind
    /// its last tile, unless all are to show.
    fn folders(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        let Frame {
            left,
            width,
            row_height,
            all_folders,
            ..
        } = self.frame;
        let (least, most) = (row_height * FOLDER_RATIOS.0, row_height * FOLDER_RATIOS.1);
        let fit = (((width + GAP) / (least + GAP)) as usize).max(2);
        let columns = count.min(fit);
        let tile = ((width + GAP) / columns as f32 - GAP).clamp(1.0, most);
        let height = row_height.min(tile / FOLDER_RATIOS.0);
        let top = self.y;
        let rect = |i: usize| Rect {
            x: left + (i % columns) as f32 * (tile + GAP),
            y: top + (i / columns) as f32 * (height + GAP),
            width: tile,
            height,
        };
        let past = count > fit;
        let last = if past && !all_folders { fit - 1 } else { count };
        self.rects.extend((0..count).map(|i| rect(i.min(last))));
        self.y = rect(last.min(count - 1)).y + height + GAP;
        self.more = past.then(|| More {
            past: fit - 1..count,
            shown: all_folders,
            rect: match all_folders {
                false => rect(last),
                true => Rect {
                    x: left,
                    y: self.y,
                    width,
                    height: FEWER,
                },
            },
        });
        if past && all_folders {
            self.y += FEWER + GAP;
        }
    }

    /// The width `photos` take at a height of 1, without the gaps.
    fn ratios(&self, photos: Range<usize>) -> f32 {
        self.photos[photos].iter().map(|p| p.ratio).sum()
    }

    /// Places `photos` side by side; returns where they end.
    fn place(&mut self, photos: Range<usize>, mut x: f32, y: f32, height: f32) -> f32 {
        for photo in &self.photos[photos] {
            let width = photo.ratio * height;
            self.rects.push(Rect {
                x,
                y,
                width,
                height,
            });
            x += width + GAP;
        }
        x - GAP
    }

    /// Rows of `photos` that fill the width.
    fn rows(&mut self, photos: Range<usize>) {
        let start = photos.start;
        for (row, height) in break_rows(&self.photos[photos], &self.frame) {
            self.place(
                start + row.start..start + row.end,
                self.frame.left,
                self.y,
                height,
            );
            self.y += height + GAP;
        }
    }

    fn heading(&mut self, photos: Range<usize>, x: f32, width: f32) {
        self.headings.push(Heading {
            day: self.photos[photos.start].day,
            photos: self.listed_from + photos.start..self.listed_from + photos.end,
            rect: Rect {
                x,
                y: self.y,
                width,
                height: HEADING,
            },
        });
    }

    fn days(&mut self) {
        let (frame, limit) = (self.frame, self.frame.width * SQUEEZE);
        let mut line: Vec<Day> = Vec::new();
        let mut used = 0.0;
        for photos in runs(self.photos) {
            let day = Day::of(self, photos);
            let width = day.width(frame.row_height);
            if !line.is_empty() && used + BETWEEN_DAYS + width > limit {
                self.line(std::mem::take(&mut line));
            }
            if width > limit {
                // A day of its own rows; the line before it was drawn above.
                self.heading(day.photos.clone(), frame.left, frame.width);
                self.y += HEADING;
                self.rows(day.photos);
                self.y += AFTER_DAY - GAP;
                continue;
            }
            used = match line.is_empty() {
                true => width,
                false => used + BETWEEN_DAYS + width,
            };
            line.push(day);
        }
        if !line.is_empty() {
            self.line(line);
        }
    }

    /// One row of short days, each under its heading.
    fn line(&mut self, days: Vec<Day>) {
        let Frame {
            left,
            width,
            row_height,
            ..
        } = self.frame;
        let fixed: f32 = days.iter().map(|d| d.gaps + d.spare).sum::<f32>()
            + BETWEEN_DAYS * (days.len() - 1) as f32;
        let ratios: f32 = days.iter().map(|d| d.ratios).sum();
        let fit = (width - fixed) / ratios;
        let filled = if fit > row_height * STRETCH {
            row_height
        } else {
            fit
        };
        let photos = &self.photos[days[0].photos.start..days[days.len() - 1].photos.end];
        let height = filled.min(most_height(photos, &self.frame));
        let mut x = left;
        for day in days {
            // Room for its heading, however low its photos.
            let room = (day.width(height)).max(day.width(filled).min(DAY_WIDTH));
            self.heading(day.photos.clone(), x, room);
            self.place(day.photos, x, self.y + HEADING, height);
            x += room + BETWEEN_DAYS;
        }
        self.y += HEADING + height + AFTER_DAY;
    }
}

/// A day that may share a row.
struct Day {
    photos: Range<usize>,
    ratios: f32,
    gaps: f32,
    /// What a narrow day takes beside its photos ([`DAY_WIDTH`]).
    spare: f32,
}

impl Day {
    fn of(build: &Build, photos: Range<usize>) -> Self {
        let ratios = build.ratios(photos.clone());
        let gaps = GAP * (photos.len() - 1) as f32;
        let natural = ratios * build.frame.row_height + gaps;
        Self {
            photos,
            ratios,
            gaps,
            spare: (DAY_WIDTH - natural).max(0.0),
        }
    }

    fn width(&self, height: f32) -> f32 {
        self.ratios * height + self.gaps + self.spare
    }
}

/// The runs of photos of one day.
fn runs(photos: &[Photo]) -> Vec<Range<usize>> {
    let mut start = 0;
    photos
        .chunk_by(|a, b| a.day == b.day)
        .map(|run| {
            start += run.len();
            start - run.len()..start
        })
        .collect()
}

/// `photos` broken into rows and each row's height, such that the heights
/// stay nearest the wanted one over all rows (as TeX breaks a paragraph),
/// not row by row, which leaves odd ones at the end.
fn break_rows(photos: &[Photo], frame: &Frame) -> Vec<(Range<usize>, f32)> {
    #[derive(Clone, Copy)]
    struct Best {
        cost: f32,
        end: usize,
        height: f32,
    }
    let n = photos.len();
    let wanted = frame.row_height;
    let mut best = vec![
        Best {
            cost: 0.0,
            end: n,
            height: wanted
        };
        n + 1
    ];
    for start in (0..n).rev() {
        best[start].cost = f32::INFINITY;
        let mut ratios = 0.0;
        let mut most = 0.0_f32;
        for end in start + 1..=n {
            ratios += photos[end - 1].ratio;
            most = most.max(most_height([&photos[end - 1]], frame));
            let wanted = frame.row_height.min(most);
            // Never nothing, however narrow the pane.
            let fit = ((frame.width - GAP * (end - start - 1) as f32) / ratios).max(1.0);
            // A last row too short to fill the width keeps the height, and
            // small pictures are not enlarged to fill it.
            let height = match end == n && fit > wanted * STRETCH {
                true => wanted,
                false => fit.min(most),
            };
            let off = (height - wanted).abs() / wanted + 0.35 * (1.0 - height / fit);
            let cost = off * off + best[end].cost;
            if cost < best[start].cost {
                best[start] = Best { cost, end, height };
            }
            // More photos only make the row lower still.
            if fit < wanted * 0.55 {
                break;
            }
        }
    }
    let mut rows = Vec::new();
    let mut start = 0;
    while start < n {
        let Best { end, height, .. } = best[start];
        rows.push((start..end, height));
        start = end;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::selection::VisibleRows as _;

    const FRAME: Frame = Frame {
        left: 8.0,
        top: 8.0,
        width: 1000.0,
        row_height: 160.0,
        all_folders: false,
        days: true,
    };

    fn date(d: u32) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(2026, 12, d)
    }

    /// `(ratio, day of December)` of each photo.
    fn photos(spec: &[(f32, u32)]) -> Vec<Photo> {
        spec.iter()
            .enumerate()
            .map(|(i, &(ratio, day))| Photo {
                path: format!("/{i}"),
                ratio,
                size: None,
                day: date(day),
            })
            .collect()
    }

    /// #2668
    #[test]
    fn two_wide_photos_fit_side_by_side_in_a_narrow_pane() {
        let wide = photos(&[(16.0 / 9.0, 3), (16.0 / 9.0, 3)]);
        for width in [300.0, 390.0, 500.0] {
            let frame = Frame {
                width,
                row_height: row_height(200.0, width),
                ..FRAME
            };
            let layout = Layout::build(&[], &wide, frame);
            let at = rects(&layout);
            assert_eq!(at[0].y, at[1].y, "{width}");
        }
        assert_eq!(row_height(200.0, 1000.0), 200.0, "a wide pane is as it was");
        assert_eq!(row_height(200.0, 90.0), LEAST_HEIGHT);
        assert_eq!(row_height(48.0, 90.0), 48.0, "never larger than asked");
    }

    fn rects(layout: &Layout) -> Vec<Rect> {
        layout.spots.rects().to_vec()
    }

    fn lines(rects: &[Rect]) -> Vec<&[Rect]> {
        rects.chunk_by(|a, b| a.y == b.y).collect()
    }

    fn right(r: &Rect) -> f32 {
        r.x + r.width
    }

    /// What must hold of any layout: every photo is there in its own
    /// proportions, in reading order, inside the width, and nothing
    /// overlaps.
    fn check(photos: &[Photo], frame: Frame) -> Layout {
        let layout = Layout::build(&[], photos, frame);
        let rects = rects(&layout);
        assert_eq!(rects.len(), photos.len());
        for (photo, r) in photos.iter().zip(&rects) {
            assert!(r.width > 0.0 && r.height > 0.0, "{r:?}");
            assert!((r.width / r.height - photo.ratio).abs() < 0.01, "{r:?}");
            assert!(r.x >= frame.left - 0.1, "{r:?}");
            assert!(right(r) <= frame.left + frame.width + 0.6, "{r:?}");
        }
        for pair in rects.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let beside = a.y == b.y && right(&a) + GAP <= b.x + 0.01;
            assert!(beside || a.y + a.height + GAP <= b.y + 0.01, "{a:?} {b:?}");
        }
        let bottom = rects.last().map_or(frame.top, |r| r.y + r.height);
        assert!(layout.bottom >= bottom);
        for h in &layout.headings {
            let first = rects[h.photos.start];
            assert!(h.rect.y + h.rect.height <= first.y + 0.01);
            assert_eq!(h.rect.x, first.x);
            assert!(h.rect.x + h.rect.width <= frame.left + frame.width + 0.6);
        }
        layout
    }

    #[test]
    fn a_wall_fills_every_row_but_a_short_last_one() {
        let ratios = [1.5, 0.67, 1.5, 1.0, 1.78, 0.75, 1.33];
        let many: Vec<(f32, u32)> = (0..60).map(|i| (ratios[i % 7], 1 + i as u32 % 9)).collect();
        for width in [320.0, 700.0, 1000.0, 2400.0] {
            let frame = Frame {
                width,
                days: false,
                ..FRAME
            };
            let layout = check(&photos(&many), frame);
            assert!(layout.headings.is_empty());
            let rects = rects(&layout);
            let lines = lines(&rects);
            let (last, full) = lines.split_last().unwrap();
            for line in full {
                let end = right(line.last().unwrap());
                assert!((end - frame.left - width).abs() < 0.5, "{width}: {end}");
                let height = line[0].height;
                assert!((90.0..260.0).contains(&height), "{width}: {height}");
            }
            assert!(last[0].height <= 160.0 * STRETCH + 0.1);
        }
        // One photo alone is not blown up to the width.
        let one = check(
            &photos(&[(1.5, 1)]),
            Frame {
                days: false,
                ..FRAME
            },
        );
        assert_eq!(rects(&one)[0].height, 160.0);
    }

    #[test]
    fn short_days_share_a_row_and_a_long_one_has_its_own() {
        let mut spec = vec![(1.5, 25), (1.5, 24), (0.75, 24)];
        spec.extend([(1.5, 20); 9]);
        spec.push((1.0, 3));
        let layout = check(&photos(&spec), FRAME);
        let days: Vec<_> = (layout.headings.iter())
            .map(|h| (h.day, h.photos.clone()))
            .collect();
        assert_eq!(
            days,
            [
                (date(25), 0..1),
                (date(24), 1..3),
                (date(20), 3..12),
                (date(3), 12..13)
            ]
        );
        let tops: Vec<f32> = layout.headings.iter().map(|h| h.rect.y).collect();
        assert_eq!(tops[0], tops[1], "two short days side by side");
        assert!(tops[1] < tops[2] && tops[2] < tops[3]);
        let photos = rects(&layout);
        assert_eq!(photos[0].y, photos[2].y);
        assert_eq!(photos[0].height, photos[2].height);
    }

    #[test]
    fn a_narrow_photo_alone_in_its_day_leaves_its_heading_room() {
        let layout = check(&photos(&[(0.4, 5), (0.4, 4), (0.4, 3)]), FRAME);
        for pair in layout.headings.windows(2) {
            assert!(pair[0].rect.width >= DAY_WIDTH - 0.1);
            assert!(pair[1].rect.x >= pair[0].rect.x + pair[0].rect.width + BETWEEN_DAYS - 0.1);
        }
    }

    #[test]
    fn odd_widths_and_counts_still_lay_out() {
        assert_eq!(check(&[], FRAME).bottom, FRAME.top);
        let spec: Vec<(f32, u32)> = (0..40)
            .map(|i| ([0.4, 4.0, 1.5][i % 3], 28 - i as u32 / 3))
            .collect();
        for width in [40.0, 90.0, 140.0, 5000.0] {
            for row_height in [120.0, 300.0] {
                for days in [false, true] {
                    let frame = Frame {
                        width,
                        row_height,
                        days,
                        ..FRAME
                    };
                    check(&photos(&spec), frame);
                }
            }
        }
        // Too narrow for even the gaps: nothing to keep but the order.
        let layout = Layout::build(
            &[],
            &photos(&spec),
            Frame {
                width: 0.0,
                ..FRAME
            },
        );
        assert_eq!(layout.spots.len(), 40);
    }

    /// Folders are equal tiles across the width; what follows is laid out
    /// as it is without them, only lower, and listed after them.
    #[test]
    fn folders_come_first_and_move_the_photos_down() {
        let photos = photos(&[(1.5, 9), (1.0, 9), (1.5, 2)]);
        let folders: Vec<String> = (0..7).map(|i| format!("/folder{i}")).collect();
        for (width, columns) in [(1000.0, 6), (400.0, 2), (100.0, 2)] {
            for (days, all_folders) in [(true, false), (true, true), (false, true)] {
                let frame = Frame {
                    width,
                    days,
                    all_folders,
                    ..FRAME
                };
                let without = Layout::build(&[], &photos, frame);
                let layout = Layout::build(&folders, &photos, frame);
                let rects = rects(&layout);
                assert_eq!(rects.len(), 10);
                let (tiles, below) = rects.split_at(7);
                assert!((right(&tiles[columns - 1]) - frame.left - width).abs() < 0.1);
                let mut end = tiles[0].y + tiles[0].height;
                for (i, tile) in tiles.iter().enumerate() {
                    // The hidden ones are where the tile for them is.
                    let i = if all_folders { i } else { i.min(columns - 1) };
                    assert_eq!((tile.x, tile.width), (tiles[i % columns].x, tiles[0].width));
                    assert_eq!(tile.y > tiles[0].y, i >= columns);
                    end = end.max(tile.y + tile.height);
                }
                let more = layout.more.clone().expect("they take more than a row");
                assert_eq!((more.past, more.shown), (columns - 1..7, all_folders));
                if all_folders {
                    assert!(more.rect.y >= end);
                    end = more.rect.y + more.rect.height;
                } else {
                    assert_eq!(more.rect, tiles[columns - 1]);
                }
                let down = below[0].y - without.spots.rects()[0].y;
                assert!((FRAME.top + down - end - GAP).abs() < 0.01);
                for (with, was) in below.iter().zip(without.spots.rects()) {
                    assert_eq!((with.x, with.width), (was.x, was.width));
                    assert!((with.y - was.y - down).abs() < 0.01);
                }
                assert!(layout.heading_of(6).is_none(), "a folder has no day");
                if days {
                    assert_eq!(layout.headings[0].photos, 7..9);
                    assert_eq!(layout.heading_of(9).unwrap().day, date(2));
                }
            }
        }
    }

    /// As many folders as fit a row fill it as well as they can without
    /// growing wide, and hide none.
    #[test]
    fn a_row_of_folders_hides_none() {
        let folders: Vec<String> = (0..6).map(|i| format!("/folder{i}")).collect();
        for count in 1..=6 {
            let layout = Layout::build(&folders[..count], &[], FRAME);
            assert!(layout.more.is_none());
            let rects = layout.spots.rects();
            let last = rects[count - 1];
            assert_eq!((last.y, last.height), (FRAME.top, FRAME.row_height));
            let fills = (right(&last) - FRAME.left - FRAME.width).abs() < 0.1;
            assert_eq!(fills, count > 4, "{count}");
            assert!(last.width <= FRAME.row_height * 1.32 + 0.1);
        }
    }

    #[test]
    fn only_the_headings_in_view_are_found() {
        let spec: Vec<(f32, u32)> = (0..90).map(|i| (1.5, 30 - i as u32 / 9)).collect();
        let layout = check(&photos(&spec), FRAME);
        assert_eq!(layout.headings.len(), 10);
        let third = layout.headings[2].rect;
        assert_eq!(layout.headings_between(third.y, third.y + 1.0), 2..3);
        assert_eq!(layout.headings_between(0.0, f32::MAX), 0..10);
        assert!(layout.headings_between(layout.bottom, f32::MAX).is_empty());
    }

    #[test]
    fn proportions_are_the_pictures_within_reason() {
        assert_eq!(ratio(Some((3000, 2000))), 1.5);
        assert_eq!(ratio(Some((1080, 20_000))), 0.4, "a whole page");
        assert_eq!(ratio(Some((20_000, 500))), 4.0, "a panorama");
        for unknown in [None, Some((0, 100)), Some((100, 0))] {
            assert_eq!(ratio(unknown), 1.5);
        }
    }

    #[test]
    fn a_photo_is_as_tall_as_what_shows_of_it() {
        assert_eq!(own_height(Some((3000, 2000))), 2000.0);
        assert_eq!(own_height(Some((400, 100))), 100.0);
        assert_eq!(
            own_height(Some((20_000, 500))),
            500.0,
            "cropped at its sides"
        );
        assert_eq!(
            own_height(Some((100, 9000))),
            250.0,
            "cropped above and below"
        );
        for unknown in [None, Some((0, 100)), Some((100, 0)), Some((1, 1))] {
            assert_eq!(own_height(unknown), f32::INFINITY, "{unknown:?}");
        }
        let panorama = Photo {
            path: "/p".into(),
            ratio: 4.0,
            size: Some((8000, 500)),
            day: None,
        };
        assert_eq!(panorama.longer_side((400.0, 100.0)), 1600.0);
        let unknown = Photo {
            size: None,
            ..panorama
        };
        assert_eq!(unknown.longer_side((150.0, 100.0)), 150.0);
    }

    /// #2592: no picture is drawn larger than it is. A wide one alone in its
    /// day used to be blown up to the width of the pane.
    #[test]
    fn small_pictures_are_not_blown_up() {
        let sized = |sizes: &[(u32, u32)], day: u32| -> Vec<Photo> {
            (sizes.iter().enumerate())
                .map(|(i, &size)| Photo {
                    path: format!("/{i}"),
                    ratio: ratio(Some(size)),
                    size: Some(size),
                    day: date(day),
                })
                .collect()
        };
        let banner = sized(&[(420, 104)], 5);
        for days in [false, true] {
            let frame = Frame { days, ..FRAME };
            let rect = rects(&check(&banner, frame))[0];
            assert_eq!(rect.height, 104.0, "days {days}: {rect:?}");
            assert_eq!(banner[0].picture((rect.width, rect.height)).1, 104.0);

            // An icon has a place that can be pressed, and is itself in it.
            let icon = sized(&[(16, 16)], 5);
            let rect = rects(&check(&icon, frame))[0];
            assert_eq!(rect.height, LEAST_HEIGHT);
            assert_eq!(icon[0].picture((rect.width, rect.height)), (16.0, 16.0));

            // Many small ones fill the width in low rows.
            let icons = sized(&[(64, 64); 100], 5);
            let rects = rects(&check(&icons, frame));
            let lines = lines(&rects);
            for line in &lines[..lines.len() - 1] {
                let end = right(line.last().unwrap());
                assert!(end > frame.left + frame.width - 64.0 - GAP, "{end}");
                assert!(line[0].height <= 64.0 && line[0].height > 50.0);
            }

            // Beside a large photo a small one is in a place as high.
            let mixed = sized(&[(3000, 2000), (60, 40)], 5);
            let layout = check(&mixed, frame);
            let small = layout.spots.rects()[1];
            assert_eq!(small.height, 160.0);
            assert_eq!(mixed[1].picture((small.width, small.height)).1, 40.0);
        }
    }

    #[test]
    fn days_are_named_from_today() {
        let today = date(28).unwrap();
        let name = |y, m, d| day_label(NaiveDate::from_ymd_opt(y, m, d), today);
        assert_eq!(name(2026, 12, 28), "Today");
        assert_eq!(name(2026, 12, 27), "Yesterday");
        assert_eq!(name(2026, 12, 25), "Fri, 25 Dec");
        assert_eq!(name(2025, 12, 5), "Fri, 5 Dec 2025");
        assert_eq!(name(2026, 12, 30), "Wed, 30 Dec", "a wrong clock");
        assert_eq!(day_label(None, today), "No date");
        assert_eq!(day_of(1_798_191_000), date(25));
        assert_eq!(day_of(-1).unwrap().to_string(), "1969-12-31");
        assert_eq!(day_of(i64::MAX), None);
    }
}
