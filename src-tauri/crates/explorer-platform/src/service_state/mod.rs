//! Durable host ownership, independent of provider execution and plugin RPC.
mod artifacts;
mod host_spools;
pub use host_spools::{HostSpoolWriter, CUSTODY_REFUSED};
mod intents;
pub mod job;
mod job_store;
pub mod model;
pub mod receipt;
mod receipts;
pub mod request;
mod rules;
mod store;
#[cfg(any(test, feature = "test-support"))]
pub mod test_fs;
pub use store::Store;
#[cfg(test)]
mod tests;
