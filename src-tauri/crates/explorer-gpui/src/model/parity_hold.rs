//! Parity-only hold (#2022): keeps a transient progress state on screen so
//! the visual parity harness can capture it. The clipboard image paste and
//! the image jobs never finish while it is on, so their progress card stays.
//!
//! Two gates, both required: the `parity-hold` cargo feature (only
//! `scripts/parity/run.sh` builds it) and `EXPLORER_GPUI_PARITY_HOLD=1` in
//! the environment (only the harness's scenes set it). Without the feature
//! the variable is never read.

pub const ENV: &str = "EXPLORER_GPUI_PARITY_HOLD";

/// Whether paste and image jobs are held in flight.
pub fn active() -> bool {
    cfg!(feature = "parity-hold") && enabled(std::env::var(ENV).ok().as_deref())
}

fn enabled(value: Option<&str>) -> bool {
    value == Some("1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_exact_one_turns_the_hold_on() {
        assert!(enabled(Some("1")));
        for value in [None, Some(""), Some("0"), Some("true"), Some(" 1")] {
            assert!(!enabled(value), "{value:?}");
        }
    }

    #[cfg(not(feature = "parity-hold"))]
    #[test]
    fn a_build_without_the_feature_ignores_the_variable() {
        // No other test reads this variable, so setting it cannot race.
        std::env::set_var(ENV, "1");
        let held = active();
        std::env::remove_var(ENV);
        assert!(!held);
    }
}
