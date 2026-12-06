//! Durable history shared by ordinary and portal processes (#2043): its model
//! and the SQLite store. The app's commands choose the database path.
pub mod model;
pub mod store;

#[cfg(test)]
#[path = "../../test_support/shared_history.rs"]
mod tests;
