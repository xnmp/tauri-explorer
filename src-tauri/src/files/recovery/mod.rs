//! Path-overlap admission runtime for native file mutations.
#[cfg(target_os = "linux")]
pub(crate) use explorer_platform::files::recovery::Runtime;
// Admission tests in the app hold claims through the platform coordinator.
#[cfg(all(test, target_os = "linux"))]
pub(crate) use explorer_platform::files::recovery::{
    resources, Access, MutationAdmission, ResourceRequest, Scope,
};

#[cfg(target_os = "linux")]
pub(crate) fn runtime(storage: std::path::PathBuf) -> Runtime {
    Runtime::new(storage)
}
