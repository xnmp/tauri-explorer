//! One watch a view keeps, registered off the UI thread (PV-a2-W1).
//!
//! A registration `stat`s the folder and asks the platform for an inotify
//! or ReadDirectoryChangesW watch; on a hung mount either blocks, so it runs
//! on the blocking pool (`AppState::spawn_registration`) and the window
//! keeps answering meanwhile. The slot's one task registers and then
//! listens, holding the watch's guard: dropping the slot (the folder is no
//! longer shown, the view closed) drops the guard, or, while the
//! registration still runs, drops the registration and the late guard with
//! it when it lands. That ownership is the handoff's generation check: a
//! registration can only ever deliver into the slot that started it.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::Task;

use crate::model::watch::{Changes, WatchGuard};

/// Where a slot's registration is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Registering,
    Listening,
    /// The platform refused the watch: the owner tries again at its next
    /// update instead of keeping a slot that hears nothing.
    Refused,
}

pub struct WatchSlot {
    phase: Rc<Cell<Phase>>,
    _task: Task<()>,
}

impl WatchSlot {
    /// Whether the registration finished without a watch.
    pub fn refused(&self) -> bool {
        self.phase.get() == Phase::Refused
    }

    /// Whether the watch registered and hears changes now (a registration
    /// still running hears nothing yet).
    pub fn listening(&self) -> bool {
        self.phase.get() == Phase::Listening
    }

    /// A slot whose task `spawn` builds from the registration's outcome:
    /// `spawn` gets a future resolving to the guard and the change stream
    /// (`None` once refused, after marking the slot) and returns the task
    /// that awaits it and listens, keeping the guard alive.
    pub fn new(
        registration: Task<Option<(WatchGuard, Changes)>>,
        spawn: impl FnOnce(Registered) -> Task<()>,
    ) -> Self {
        let phase = Rc::new(Cell::new(Phase::Registering));
        let task = spawn(Registered {
            registration,
            phase: phase.clone(),
        });
        Self { phase, _task: task }
    }
}

/// The registration a slot's task awaits.
pub struct Registered {
    registration: Task<Option<(WatchGuard, Changes)>>,
    phase: Rc<Cell<Phase>>,
}

impl Registered {
    /// The watch once it registered; `None` (the slot marked refused) when
    /// the platform refused it.
    pub async fn watch(self) -> Option<(WatchGuard, Changes)> {
        let watched = self.registration.await;
        self.phase.set(if watched.is_some() {
            Phase::Listening
        } else {
            Phase::Refused
        });
        watched
    }
}
