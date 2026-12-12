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
//!
//! Watch before read: a view reads what a slot watches only once the slot
//! [landed](WatchSlot::landed), as the pane reads its folder once its watch
//! registered, so a change after the read starts is always heard.

use std::collections::HashMap;
use std::time::Duration;

use futures::channel::oneshot;
use futures::future::{FutureExt as _, Shared};
use futures::StreamExt as _;
use gpui_kit::{Context, Task};

use crate::model::watch::Watched;

pub struct WatchSlot {
    /// Resolves once the registration finished: `true` with a watch,
    /// `false` refused. Cancelled if the slot's task went first.
    landed: Shared<oneshot::Receiver<bool>>,
    _task: Task<()>,
}

impl WatchSlot {
    /// A slot whose task `spawn` builds: it gets the registration
    /// ([`Registered::watch`]) and returns the task that awaits it and
    /// listens, keeping the guard alive.
    pub fn new(registration: Task<Watched>, spawn: impl FnOnce(Registered) -> Task<()>) -> Self {
        let (tx, rx) = oneshot::channel();
        let task = spawn(Registered {
            registration,
            landed: tx,
        });
        Self {
            landed: rx.shared(),
            _task: task,
        }
    }

    /// A slot that runs `changed` on `T` for every burst of changes it
    /// hears (`debounce` after the first, the rest drained into it), until
    /// the slot or `T` goes.
    pub fn listen<T: 'static>(
        registration: Task<Watched>,
        debounce: Duration,
        landing: Landing,
        cx: &mut Context<T>,
        changed: impl Fn(&mut T, &mut Context<T>) + 'static,
    ) -> Self {
        Self::new(registration, |reg| {
            cx.spawn(async move |this, cx| {
                let Some((_guard, mut rx)) = reg.watch().await else {
                    return;
                };
                if landing == Landing::Changed
                    && this.update(cx, |this, cx| changed(this, cx)).is_err()
                {
                    return;
                }
                while rx.next().await.is_some() {
                    if !debounce.is_zero() {
                        cx.background_executor().timer(debounce).await;
                    }
                    while rx.try_recv().is_ok() {}
                    if this.update(cx, |this, cx| changed(this, cx)).is_err() {
                        break;
                    }
                }
            })
        })
    }

    fn outcome(&self) -> Option<bool> {
        self.landed.clone().now_or_never().and_then(Result::ok)
    }

    /// Whether the registration finished without a watch.
    pub fn refused(&self) -> bool {
        self.outcome() == Some(false)
    }

    /// Whether the watch registered and hears changes now (a registration
    /// still running hears nothing yet).
    pub fn listening(&self) -> bool {
        self.outcome() == Some(true)
    }

    /// Resolves once the registration finished, either way, or the slot
    /// went: a read that awaits it starts watched (or unwatchable).
    pub fn landed(&self) -> impl std::future::Future<Output = ()> + 'static {
        self.landed.clone().map(|_| ())
    }
}

/// What a [`WatchSlot::listen`] slot does when its watch registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landing {
    /// Nothing: its owner reads only after it landed ([`WatchSlot::landed`]).
    Quiet,
    /// Runs `changed` once: what it watches was read before the watch (a
    /// repository root found by reading the statuses, a refused watch
    /// asked for again).
    Changed,
}

/// The registration a slot's task awaits.
pub struct Registered {
    registration: Task<Watched>,
    landed: oneshot::Sender<bool>,
}

impl Registered {
    /// The watch once it registered, `None` once refused; either way the
    /// slot has landed when this returns.
    pub async fn watch(self) -> Watched {
        let watched = self.registration.await;
        let _ = self.landed.send(watched.is_some());
        watched
    }
}

/// Keeps exactly one slot per `wanted` key: drops the others (a
/// registration still running goes with its slot) and asks again for a
/// refused one, with `make`. Returns the keys it made a slot for.
pub fn reconcile(
    slots: &mut HashMap<String, WatchSlot>,
    wanted: impl IntoIterator<Item = String>,
    mut make: impl FnMut(&str) -> WatchSlot,
) -> Vec<String> {
    let wanted: Vec<String> = wanted.into_iter().collect();
    slots.retain(|key, slot| wanted.contains(key) && !slot.refused());
    let mut made = Vec::new();
    for key in wanted {
        if !slots.contains_key(&key) {
            let slot = make(&key);
            slots.insert(key.clone(), slot);
            made.push(key);
        }
    }
    made
}
