//! CSS timing functions (`cubic-bezier()` and its keywords), for motion
//! that must follow the WebView's curves.

/// CSS `cubic-bezier(x1, y1, x2, y2)` at progress `t`: 0 at or before 0,
/// 1 at or after 1, and a non-finite progress counts as done.
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    if !t.is_finite() || t >= 1.0 {
        return 1.0;
    }
    if t <= 0.0 {
        return 0.0;
    }
    let bezier = |p1: f32, p2: f32, s: f32| {
        let r = 1.0 - s;
        3.0 * r * r * s * p1 + 3.0 * r * s * s * p2 + s * s * s
    };
    // x(s) rises monotonically (x1, x2 in 0..1): bisect for the s where it
    // reaches t.
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..32 {
        let mid = (lo + hi) / 2.0;
        if bezier(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bezier(y1, y2, (lo + hi) / 2.0)
}

/// CSS `ease` (`cubic-bezier(0.25, 0.1, 0.25, 1)`).
pub fn ease(t: f32) -> f32 {
    cubic_bezier(0.25, 0.1, 0.25, 1.0, t)
}

/// CSS `ease-in-out` (`cubic-bezier(0.42, 0, 0.58, 1)`).
pub fn ease_in_out(t: f32) -> f32 {
    cubic_bezier(0.42, 0.0, 0.58, 1.0, t)
}

/// CSS `ease-out` (`cubic-bezier(0, 0, 0.58, 1)`).
pub fn ease_out(t: f32) -> f32 {
    cubic_bezier(0.0, 0.0, 0.58, 1.0, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keywords_follow_their_css_curves() {
        for f in [ease, ease_in_out, ease_out] {
            assert_eq!(f(0.0), 0.0);
            assert!((f(1.0) - 1.0).abs() < 1e-5);
            assert_eq!(f(f32::NAN), 1.0);
            assert_eq!(f(-3.0), 0.0);
            let mut last = 0.0;
            for i in 1..=20 {
                let y = f(i as f32 / 20.0);
                assert!(y >= last, "monotonic");
                last = y;
            }
        }
        // Reference values (WebKit's UnitBezier): ease-out at 0.5 is about
        // 0.69, ease at 0.5 about 0.80, ease-in-out symmetric about 0.5.
        assert!((ease_out(0.5) - 0.69).abs() < 0.02, "{}", ease_out(0.5));
        assert!((ease(0.5) - 0.80).abs() < 0.02, "{}", ease(0.5));
        assert!((ease_in_out(0.5) - 0.5).abs() < 1e-3);
        assert!((ease_in_out(0.25) + ease_in_out(0.75) - 1.0).abs() < 1e-3);
    }
}
