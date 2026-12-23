//! How long the launch took, as one log line: `scripts/startup-timing.py`
//! compares builds by it, and a user's log shows a slow launch.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

static STARTED: OnceLock<Instant> = OnceLock::new();

/// First thing in `main`: the times count from here.
pub fn begin() {
    let _ = STARTED.set(Instant::now());
}

/// Time since [`begin`]; `None` in a process that did not call it.
pub fn elapsed() -> Option<Duration> {
    STARTED.get().map(Instant::elapsed)
}

/// `ready`: the platform runs the app; `window`: the launch's windows exist;
/// `frame`: the first of them has shown a frame.
pub fn report(ready: Duration, window: Duration, frame: Duration) -> String {
    let ms = |time: Duration| time.as_secs_f64() * 1000.;
    format!(
        "Startup: ready={:.1}ms window={:.1}ms first-frame={:.1}ms",
        ms(ready),
        ms(window),
        ms(frame)
    )
}
