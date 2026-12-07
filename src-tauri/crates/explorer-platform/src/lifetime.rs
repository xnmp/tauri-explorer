//! The lifetime token a shell hands platform services (#2043): a renderer, a
//! window or a single request. Services check it, wait on it and stop when
//! the shell retires it; the Tauri app retires a window's renderer owner when
//! that renderer is replaced or destroyed (`renderer_owner`).
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// Cancellation identity for a native resource lifetime (renderer or request).
#[derive(Clone, Default, Debug)]
pub struct Owner(Arc<Lifetime>);

#[derive(Default, Debug)]
struct Lifetime {
    retired: AtomicBool,
    changed: tokio::sync::Notify,
}

impl Owner {
    pub fn retire(&self) {
        if !self.0.retired.swap(true, Ordering::AcqRel) {
            self.0.changed.notify_waiters();
        }
    }
    pub fn active(&self) -> bool {
        !self.0.retired.load(Ordering::Acquire)
    }

    /// Blocking workers share the same cancellation identity as async waiters.
    pub fn cancellation_flag(&self) -> &AtomicBool {
        &self.0.retired
    }
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Install the waiter before checking the flag: notify_waiters does not
    /// retain a permit for a future that has not registered yet.
    pub async fn retired(&self) {
        let notified = self.0.changed.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if self.active() {
            notified.await;
        }
    }
}
