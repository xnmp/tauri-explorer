//! Path and lock identity value types for the reservation coordinator.
#[cfg(any(unix, test))]
pub use crate::files::object_id::ObjectId;
#[cfg(any(unix, test))]
use serde::{Deserialize, Serialize};
#[cfg(any(unix, test))]
use std::path::PathBuf;

#[cfg(any(unix, test))]
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NativePath(#[serde(with = "super::native_path")] pub PathBuf);

#[cfg(any(unix, test))]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockIdentity {
    pub name: String,
    pub object: ObjectId,
    pub nonce: String,
}

#[cfg(any(unix, test))]
impl LockIdentity {
    pub fn validate(&self) -> std::io::Result<()> {
        let valid_hex = |value: &str| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        };
        if !self.name.strip_suffix(".lock").is_some_and(valid_hex) || !valid_hex(&self.nonce) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Recovery owner lock has an invalid name or nonce",
            ));
        }
        Ok(())
    }
}
