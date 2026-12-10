//! Durable history shared by ordinary and portal processes (#2043): its model
//! and the SQLite store, which also owns the database path (`store::default_path`).
pub mod model;
pub mod store;

#[cfg(test)]
#[path = "../../test_support/shared_history.rs"]
mod tests;
