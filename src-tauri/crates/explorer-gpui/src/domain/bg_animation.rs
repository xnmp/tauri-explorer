//! A colour theme's animated background (`--theme-bg-animation`, AUD-1):
//! the WebView's `background-animations/{starfield,particles}.ts`, as a
//! pure simulation the view steps and draws.
//!
//! The WebView steps once per `requestAnimationFrame` (a 60 Hz display's
//! frame); this steps on elapsed time measured in those frames, so the
//! motion is the WebView's on a 60 Hz display at any frame rate. A long gap
//! (the window was hidden, so no frames came) resumes where it stopped, as
//! the WebView's paused loop does, rather than jumping ahead.
//!
//! Coordinates are CSS pixels of the canvas (the window over the app
//! zoom); colours are the theme's `--text-primary` and `--accent`.

use crate::domain::theme::Rgba;

/// The animations a theme can name (`registry.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Starfield,
    Particles,
}

impl Kind {
    /// `getThemeAnimation()`: the variable's value with its quotes removed;
    /// `none`, empty or an unregistered name draws nothing.
    pub fn parse(value: &str) -> Option<Kind> {
        match value.trim().replace(['"', '\''], "").as_str() {
            "starfield" => Some(Kind::Starfield),
            "particles" => Some(Kind::Particles),
            _ => None,
        }
    }
}

/// One `requestAnimationFrame` step of the WebView, in milliseconds.
pub const FRAME_MS: f64 = 1000.0 / 60.0;

/// The most frames one step advances: a stall resumes instead of jumping.
pub const MAX_STEP_FRAMES: f64 = 4.0;

const STAR_COUNT: usize = 80;
const CONSTELLATION_DISTANCE: f32 = 100.0;
const CONSTELLATION_CHANCE: f32 = 0.3;

const PARTICLE_COUNT: usize = 60;
const CONNECTION_DISTANCE: f32 = 120.0;
const SPEED: f32 = 0.3;

/// A line to stroke.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub width: f32,
    pub color: Rgba,
}

/// A filled circle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dot {
    pub center: (f32, f32),
    pub radius: f32,
    pub color: Rgba,
}

/// What one frame draws: the lines first, then the dots over them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    pub lines: Vec<Line>,
    pub dots: Vec<Dot>,
}

/// The theme colours a renderer reads (`AnimationColors`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colors {
    pub primary: Rgba,
    pub accent: Rgba,
}

/// `${hex}${alpha byte}`: the colour with `alpha` (0..1) rounded to a byte.
fn with_alpha(c: Rgba, alpha: f32) -> Rgba {
    Rgba(c.0, c.1, c.2, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// A small deterministic generator standing in for `Math.random()`
/// (SplitMix64), so a seed replays one field.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }

    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Star {
    x: f32,
    y: f32,
    radius: f32,
    base_opacity: f32,
    twinkle_speed: f32,
    twinkle_offset: f32,
}

/// A precomputed constellation line between two stars.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Constellation {
    pub a: usize,
    pub b: usize,
    pub alpha: f32,
}

/// `computeConstellations`: nearby pairs, chosen by a seed from their
/// indices so the pattern is stable; stars never move.
pub fn constellations(stars: &[(f32, f32)]) -> Vec<Constellation> {
    let mut lines = Vec::new();
    for i in 0..stars.len() {
        for j in i + 1..stars.len() {
            let (dx, dy) = (stars[i].0 - stars[j].0, stars[i].1 - stars[j].1);
            let dist = (dx * dx + dy * dy).sqrt();
            if dist >= CONSTELLATION_DISTANCE {
                continue;
            }
            let seed = (i * 7 + j * 13) % 100;
            if (seed as f32) / 100.0 < CONSTELLATION_CHANCE {
                lines.push(Constellation {
                    a: i,
                    b: j,
                    alpha: (1.0 - dist / CONSTELLATION_DISTANCE) * 0.08,
                });
            }
        }
    }
    lines
}

#[derive(Debug, Clone, PartialEq)]
struct Particle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    radius: f32,
    opacity: f32,
}

#[derive(Debug, Clone, PartialEq)]
enum Field {
    Starfield {
        stars: Vec<Star>,
        lines: Vec<Constellation>,
        /// Frames elapsed (`time`).
        time: f64,
    },
    Particles(Vec<Particle>),
}

/// One running animation: its field, laid out over the canvas it started
/// on, and the colours it draws with.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub kind: Kind,
    pub colors: Colors,
    field: Field,
}

impl Animation {
    /// Starts `kind` on a `width` x `height` canvas, its random layout from
    /// `seed` (the renderers' `Array.from(..., Math.random)`).
    pub fn start(kind: Kind, colors: Colors, width: f32, height: f32, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let field = match kind {
            Kind::Starfield => {
                let stars: Vec<Star> = (0..STAR_COUNT)
                    .map(|_| Star {
                        x: rng.unit() * width,
                        y: rng.unit() * height,
                        radius: rng.unit() * 1.2 + 0.3,
                        base_opacity: rng.unit() * 0.5 + 0.15,
                        twinkle_speed: rng.unit() * 0.02 + 0.005,
                        twinkle_offset: rng.unit() * std::f32::consts::TAU,
                    })
                    .collect();
                let at: Vec<(f32, f32)> = stars.iter().map(|s| (s.x, s.y)).collect();
                Field::Starfield {
                    lines: constellations(&at),
                    stars,
                    time: 0.0,
                }
            }
            Kind::Particles => Field::Particles(
                (0..PARTICLE_COUNT)
                    .map(|_| Particle {
                        x: rng.unit() * width,
                        y: rng.unit() * height,
                        vx: (rng.unit() - 0.5) * SPEED,
                        vy: (rng.unit() - 0.5) * SPEED,
                        radius: rng.unit() * 1.5 + 0.5,
                        opacity: rng.unit() * 0.4 + 0.1,
                    })
                    .collect(),
            ),
        };
        Animation {
            kind,
            colors,
            field,
        }
    }

    /// Advances by `elapsed_ms` (capped at [`MAX_STEP_FRAMES`]) on a canvas
    /// now `width` x `height`: particles bounce off its current edges, as
    /// the WebView reads `offsetWidth` every frame.
    pub fn step(&mut self, elapsed_ms: f64, width: f32, height: f32) {
        let frames = (elapsed_ms / FRAME_MS).clamp(0.0, MAX_STEP_FRAMES);
        match &mut self.field {
            Field::Starfield { time, .. } => *time += frames,
            Field::Particles(ps) => {
                let f = frames as f32;
                for p in ps {
                    p.x += p.vx * f;
                    p.y += p.vy * f;
                    if p.x < 0.0 || p.x > width {
                        p.vx = -p.vx;
                    }
                    if p.y < 0.0 || p.y > height {
                        p.vy = -p.vy;
                    }
                }
            }
        }
    }

    /// What the canvas shows now.
    pub fn frame(&self) -> Frame {
        let Colors { primary, accent } = self.colors;
        match &self.field {
            Field::Starfield { stars, lines, time } => Frame {
                lines: lines
                    .iter()
                    .map(|l| Line {
                        from: (stars[l.a].x, stars[l.a].y),
                        to: (stars[l.b].x, stars[l.b].y),
                        width: 0.4,
                        color: with_alpha(accent, l.alpha),
                    })
                    .collect(),
                dots: stars
                    .iter()
                    .map(|s| {
                        let twinkle = (*time as f32 * s.twinkle_speed + s.twinkle_offset).sin();
                        Dot {
                            center: (s.x, s.y),
                            radius: (s.radius + twinkle * 0.2).max(0.2),
                            color: with_alpha(primary, s.base_opacity + twinkle * 0.15),
                        }
                    })
                    .collect(),
            },
            Field::Particles(ps) => {
                let mut lines = Vec::new();
                for (i, a) in ps.iter().enumerate() {
                    for b in &ps[i + 1..] {
                        let (dx, dy) = (a.x - b.x, a.y - b.y);
                        let dist = (dx * dx + dy * dy).sqrt();
                        if dist < CONNECTION_DISTANCE {
                            lines.push(Line {
                                from: (a.x, a.y),
                                to: (b.x, b.y),
                                width: 0.5,
                                color: with_alpha(
                                    accent,
                                    (1.0 - dist / CONNECTION_DISTANCE) * 0.15,
                                ),
                            });
                        }
                    }
                }
                Frame {
                    lines,
                    dots: ps
                        .iter()
                        .map(|p| Dot {
                            center: (p.x, p.y),
                            radius: p.radius,
                            color: with_alpha(accent, p.opacity),
                        })
                        .collect(),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLORS: Colors = Colors {
        primary: Rgba(230, 237, 243, 255),
        accent: Rgba(93, 229, 213, 255),
    };

    #[test]
    fn theme_values_parse_as_the_registry_reads_them() {
        assert_eq!(Kind::parse("'starfield'"), Some(Kind::Starfield));
        assert_eq!(Kind::parse(" \"particles\" "), Some(Kind::Particles));
        assert_eq!(Kind::parse("none"), None);
        assert_eq!(Kind::parse("'none'"), None);
        assert_eq!(Kind::parse(""), None);
        assert_eq!(
            Kind::parse("'aurora'"),
            None,
            "unregistered names draw nothing"
        );
    }

    #[test]
    fn a_starfield_has_eighty_stars_in_the_canvas_in_the_theme_colours() {
        let a = Animation::start(Kind::Starfield, COLORS, 800.0, 600.0, 7);
        let f = a.frame();
        assert_eq!(f.dots.len(), 80);
        for d in &f.dots {
            assert!((0.0..800.0).contains(&d.center.0) && (0.0..600.0).contains(&d.center.1));
            // radius 0.3..1.5 plus or minus 0.2 of twinkle, never under 0.2
            assert!((0.2..=1.7).contains(&d.radius), "{d:?}");
            assert_eq!((d.color.0, d.color.1, d.color.2), (230, 237, 243));
            // base 0.15..0.65 plus or minus 0.15
            assert!(d.color.3 <= (0.8f32 * 255.0).round() as u8, "{d:?}");
        }
        for l in &f.lines {
            assert_eq!((l.color.0, l.color.1, l.color.2), (93, 229, 213));
            assert!(l.color.3 <= (0.08f32 * 255.0).round() as u8);
            assert_eq!(l.width, 0.4);
        }
    }

    #[test]
    fn stars_twinkle_in_place_and_the_constellations_hold() {
        let mut a = Animation::start(Kind::Starfield, COLORS, 1200.0, 800.0, 3);
        let before = a.frame();
        a.step(FRAME_MS * 3.0, 1200.0, 800.0);
        let after = a.frame();
        assert_eq!(before.lines, after.lines, "stars never move");
        let moved = before
            .dots
            .iter()
            .zip(&after.dots)
            .filter(|(x, y)| x.center != y.center)
            .count();
        assert_eq!(moved, 0);
        assert_ne!(before.dots, after.dots, "brightness and size change");
    }

    #[test]
    fn constellations_join_only_near_pairs_the_index_seed_picks() {
        // (0,1): seed 13 -> 0.13 < 0.3, joined; (0,2): 26 -> joined but far;
        // (1,2): 7 + 26 = 33 -> not chosen.
        let lines = constellations(&[(0.0, 0.0), (50.0, 0.0), (300.0, 0.0)]);
        assert_eq!(lines.len(), 1);
        assert_eq!((lines[0].a, lines[0].b), (0, 1));
        assert!((lines[0].alpha - 0.04).abs() < 1e-6);
        let near = constellations(&[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)]);
        assert_eq!(
            near.iter().map(|l| (l.a, l.b)).collect::<Vec<_>>(),
            [(0, 1), (0, 2)]
        );
    }

    #[test]
    fn particles_drift_at_the_webview_speed_and_stay_inside_by_bouncing() {
        let (w, h) = (400.0, 300.0);
        let mut a = Animation::start(Kind::Particles, COLORS, w, h, 11);
        let f0 = a.frame();
        assert_eq!(f0.dots.len(), 60);
        a.step(FRAME_MS, w, h);
        let f1 = a.frame();
        for (p, q) in f0.dots.iter().zip(&f1.dots) {
            let d = ((p.center.0 - q.center.0).powi(2) + (p.center.1 - q.center.1).powi(2)).sqrt();
            // |v| <= 0.15 per axis per frame
            assert!(d <= 0.15f32.hypot(0.15) + 1e-4, "{d}");
        }
        for _ in 0..20_000 {
            a.step(FRAME_MS, w, h);
        }
        for d in a.frame().dots {
            // A bounce turns a particle back within one step of the edge.
            assert!((-0.2..=w + 0.2).contains(&d.center.0), "{d:?}");
            assert!((-0.2..=h + 0.2).contains(&d.center.1), "{d:?}");
            assert_eq!((d.color.0, d.color.1, d.color.2), (93, 229, 213));
            assert!((26..=128).contains(&d.color.3), "opacity 0.1..0.5: {d:?}");
        }
    }

    #[test]
    fn particle_links_fade_with_distance_to_nothing_at_120px() {
        let a = Animation::start(Kind::Particles, COLORS, 1000.0, 1000.0, 5);
        for l in a.frame().lines {
            let d = ((l.from.0 - l.to.0).powi(2) + (l.from.1 - l.to.1).powi(2)).sqrt();
            assert!(d < 120.0);
            let want = ((1.0 - d / 120.0) * 0.15 * 255.0).round() as u8;
            assert_eq!(l.color.3, want);
            assert_eq!(l.width, 0.5);
        }
    }

    #[test]
    fn time_steps_in_webview_frames_and_a_stall_resumes_in_place() {
        let mut slow = Animation::start(Kind::Particles, COLORS, 500.0, 500.0, 9);
        let mut fast = slow.clone();
        // Two 30 Hz frames move as far as four 60 Hz ones.
        for _ in 0..2 {
            slow.step(FRAME_MS * 2.0, 500.0, 500.0);
        }
        for _ in 0..4 {
            fast.step(FRAME_MS, 500.0, 500.0);
        }
        for (a, b) in slow.frame().dots.iter().zip(fast.frame().dots.iter()) {
            assert!((a.center.0 - b.center.0).abs() < 1e-3);
        }
        // A ten-second gap advances at most MAX_STEP_FRAMES.
        let mut stalled = Animation::start(Kind::Particles, COLORS, 500.0, 500.0, 9);
        let mut capped = stalled.clone();
        stalled.step(10_000.0, 500.0, 500.0);
        capped.step(FRAME_MS * MAX_STEP_FRAMES, 500.0, 500.0);
        assert_eq!(stalled, capped);
        // Negative or NaN-free zero time changes nothing.
        let mut still = Animation::start(Kind::Starfield, COLORS, 500.0, 500.0, 9);
        let before = still.frame();
        still.step(-5.0, 500.0, 500.0);
        assert_eq!(before, still.frame());
    }

    #[test]
    fn a_seed_replays_one_field_and_another_differs() {
        let a = Animation::start(Kind::Starfield, COLORS, 640.0, 480.0, 1);
        let b = Animation::start(Kind::Starfield, COLORS, 640.0, 480.0, 1);
        let c = Animation::start(Kind::Starfield, COLORS, 640.0, 480.0, 2);
        assert_eq!(a, b);
        assert_ne!(a.frame().dots, c.frame().dots);
    }

    #[test]
    fn an_empty_canvas_starts_without_panicking() {
        for kind in [Kind::Starfield, Kind::Particles] {
            let mut a = Animation::start(kind, COLORS, 0.0, 0.0, 4);
            a.step(FRAME_MS, 0.0, 0.0);
            assert!(!a.frame().dots.is_empty());
        }
    }
}
