//! The ordered copy/move session engine is the platform's
//! (`explorer_platform::files::copy_session`, #2043). The app keeps the native
//! copy `Work`, which binds each item to its recovery runtime.
pub(crate) use explorer_platform::files::copy_session::*;
mod worker;
pub(crate) use worker::NativeWork;

#[cfg(all(test, target_os = "linux"))]
#[path = "../../test_support/copy_session.rs"]
mod tests;

#[cfg(test)]
#[path = "../../test_support/session_cancellation.rs"]
mod cancellation_tests;
