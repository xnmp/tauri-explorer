//! At most one run of a blocking job in flight, with requests made during
//! a run coalesced into one follow-up run.
//!
//! Filesystem probes (does this recent path still exist, list this folder)
//! can block for as long as a hung network mount does. Each one holds a
//! thread of GPUI's fixed background pool meanwhile, so starting a fresh
//! probe per request (every window activation, every typing pause) would
//! park the whole pool on one dead mount and stop listings from loading.
//! A request that arrives while a run is in flight cannot be served by it
//! (the run's snapshot predates the request), so it waits for exactly one
//! follow-up run, shared by every request made meanwhile.

/// `W` is whatever a request wants back when its run finishes (a waiter, or
/// the request's own input).
#[derive(Debug)]
pub struct Coalesce<W> {
    running: bool,
    current: Vec<W>,
    next: Vec<W>,
    again: bool,
}

impl<W> Default for Coalesce<W> {
    fn default() -> Self {
        Self {
            running: false,
            current: Vec::new(),
            next: Vec::new(),
            again: false,
        }
    }
}

impl<W> Coalesce<W> {
    /// A request. Returns true when the caller must start a run now;
    /// otherwise the request rides on the follow-up run.
    pub fn request(&mut self, waiter: Option<W>) -> bool {
        if self.running {
            self.next.extend(waiter);
            self.again = true;
            return false;
        }
        self.running = true;
        self.current.extend(waiter);
        true
    }

    /// The run finished. Returns the requests it served, and whether the
    /// caller must start the follow-up run now (for the requests
    /// returned by [`Coalesce::pending`]).
    pub fn finish(&mut self) -> (Vec<W>, bool) {
        let served = std::mem::take(&mut self.current);
        if std::mem::take(&mut self.again) {
            self.current = std::mem::take(&mut self.next);
            (served, true)
        } else {
            self.running = false;
            (served, false)
        }
    }

    /// The requests the running run will serve.
    pub fn pending(&self) -> &[W] {
        &self.current
    }

    pub fn is_running(&self) -> bool {
        self.running
    }
}

#[cfg(test)]
mod tests {
    use super::Coalesce;

    #[test]
    fn requests_during_a_run_share_one_follow_up_run() {
        let mut c = Coalesce::default();
        assert!(c.request(Some(1)), "the first request starts a run");
        for w in 2..10 {
            assert!(!c.request(Some(w)), "no second concurrent run");
        }
        let (served, again) = c.finish();
        assert_eq!(served, [1]);
        assert!(again, "one follow-up run");
        assert_eq!(c.pending(), (2..10).collect::<Vec<_>>());
        let (served, again) = c.finish();
        assert_eq!(served, (2..10).collect::<Vec<_>>());
        assert!(!again);
        assert!(!c.is_running());
        assert!(c.request(None), "idle again: a request starts a run");
    }

    #[test]
    fn a_request_without_a_waiter_still_earns_the_follow_up() {
        let mut c: Coalesce<u8> = Coalesce::default();
        assert!(c.request(None));
        assert!(!c.request(None));
        assert_eq!(c.finish(), (vec![], true));
        assert_eq!(c.finish(), (vec![], false));
    }
}
