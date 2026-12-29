//! The `$I` record of a Recycle Bin item, version 2 (Windows 10 and later).
//!
//! The bin keeps each item as two entries with one random name: `$R…` is the
//! item itself, `$I…` says where it came from. Little-endian, in order: the
//! version (`i64`), the item's size in bytes (`i64`), when it was deleted
//! (`FILETIME`, `i64`), how many UTF-16 units the path has with its NUL
//! (`i32`), then the path and its NUL.

const VERSION: i64 = 2;
/// Seconds from 1601, where `FILETIME` starts, to 1970.
const UNIX_EPOCH_SECONDS: u64 = 11_644_473_600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub size: u64,
    /// 100 ns steps since 1601.
    pub deleted_at: u64,
    /// The full original path, without a NUL.
    pub path: Vec<u16>,
}

pub fn filetime(at: std::time::SystemTime) -> u64 {
    let since = at.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (since.as_secs() + UNIX_EPOCH_SECONDS) * 10_000_000 + u64::from(since.subsec_nanos() / 100)
}

impl Record {
    /// `None` for what the format cannot hold.
    pub fn encode(&self) -> Option<Vec<u8>> {
        if self.path.is_empty() || self.path.contains(&0) {
            return None;
        }
        let units = i32::try_from(self.path.len() + 1).ok()?;
        let mut out = Vec::with_capacity(28 + 2 * (self.path.len() + 1));
        out.extend(VERSION.to_le_bytes());
        out.extend(i64::try_from(self.size).ok()?.to_le_bytes());
        out.extend(i64::try_from(self.deleted_at).ok()?.to_le_bytes());
        out.extend(units.to_le_bytes());
        for unit in self.path.iter().chain(&[0]) {
            out.extend(unit.to_le_bytes());
        }
        Some(out)
    }

    /// Reads one back.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let number = |at: usize| Some(i64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
        let units = i32::from_le_bytes(bytes.get(24..28)?.try_into().ok()?);
        let units = usize::try_from(units).ok()?;
        let mut path: Vec<u16> = bytes
            .get(28..)?
            .get(..units.checked_mul(2)?)?
            .as_chunks()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        (number(0)? == VERSION && path.pop() == Some(0)).then_some(Self {
            size: number(8)? as u64,
            deleted_at: number(16)? as u64,
            path,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn a_record_has_the_documented_layout() {
        let record = Record {
            size: 0x0102,
            deleted_at: filetime(UNIX_EPOCH + Duration::from_nanos(1_500_000_100)),
            path: r"C:\a".encode_utf16().collect(),
        };
        let bytes = record.encode().unwrap();
        assert_eq!(bytes[..8], [2, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(bytes[8..16], [2, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            bytes[16..24],
            (116_444_736_000_000_000_i64 + 15_000_001).to_le_bytes()
        );
        assert_eq!(bytes[24..28], [5, 0, 0, 0]);
        assert_eq!(bytes[28..], *b"C\0:\0\\\0a\0\0\0");
        assert_eq!(Record::decode(&bytes), Some(record));
    }

    #[test]
    fn what_the_format_cannot_hold_is_refused() {
        let record = |size, path: &[u16]| Record {
            size,
            deleted_at: 0,
            path: path.to_vec(),
        };
        assert_eq!(record(0, &[]).encode(), None);
        assert_eq!(record(0, &[67, 0, 58]).encode(), None);
        assert_eq!(record(u64::MAX, &[67]).encode(), None);
        // Read from disk, a length may be anything.
        let mut bytes = record(0, &[67]).encode().unwrap();
        for units in [-1, i32::MIN, 0, 3, i32::MAX] {
            bytes[24..28].copy_from_slice(&units.to_le_bytes());
            assert_eq!(Record::decode(&bytes), None, "{units}");
        }
    }
}
