//! Recycle Bin index record, version 2 (Windows 10 and later).
//!
//! Layout, little-endian: version (u64), original size in bytes (u64),
//! deletion time as FILETIME (u64), original path length in UTF-16 units
//! including its terminator (u32), then the UTF-16 path and terminator.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

pub(super) const VERSION: u64 = 2;
const HEADER_LEN: usize = 28;
/// Index files above this size are not records this module understands.
pub(super) const MAX_RECORD_LEN: usize = HEADER_LEN + 2 * (32 * 1024 + 1);

/// Deletion time in 100 ns units since 1601-01-01 UTC (a Windows FILETIME).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FileTime(pub(super) u64);

impl FileTime {
    pub(super) fn now() -> Self {
        // Seconds between 1601-01-01 and 1970-01-01.
        const EPOCH_GAP_SECONDS: u64 = 11_644_473_600;
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let ticks = (EPOCH_GAP_SECONDS + unix.as_secs()) * 10_000_000
            + u64::from(unix.subsec_nanos() / 100);
        Self(ticks)
    }
}

/// A parsed index file.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct IndexEntry {
    pub(super) format: u64,
    pub(super) item_bytes: u64,
    pub(super) recycled_at: FileTime,
    /// Where a restore puts the item back, without the terminator.
    pub(super) restore_to: Vec<u16>,
}

const BACKSLASH: u16 = b'\\' as u16;
const SLASH: u16 = b'/' as u16;
const COLON: u16 = b':' as u16;
const DOT: u16 = b'.' as u16;

/// Restore destinations must fit `MAX_PATH` with their terminator: longer
/// ones are left to Shell, which decides how to handle them.
const MAX_ORIGINAL_LEN: usize = 259;

/// The restore destination stored in the record: a plain `X:\...` path.
/// Verbatim prefixes are removed; UNC, device, relative, stream and
/// dot-segment paths are refused because their restore target is ambiguous.
pub(super) fn original_path(path: &Path) -> Option<Vec<u16>> {
    let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
    let verbatim: Vec<u16> = r"\\?\".encode_utf16().collect();
    if units.starts_with(&verbatim) {
        units.drain(..verbatim.len());
    }
    for unit in &mut units {
        if *unit == SLASH {
            *unit = BACKSLASH;
        }
    }
    if units.len() > MAX_ORIGINAL_LEN {
        return None;
    }
    let drive = units.first().copied()?;
    let is_letter = matches!(drive, 0x41..=0x5A | 0x61..=0x7A);
    if !is_letter || units.get(1) != Some(&COLON) || units.get(2) != Some(&BACKSLASH) {
        return None;
    }
    let rest = &units[3..];
    if rest.is_empty() || rest.contains(&0) || rest.contains(&COLON) {
        return None;
    }
    let mut segments = rest.split(|unit| *unit == BACKSLASH);
    if segments.any(|segment| segment.is_empty() || segment == [DOT] || segment == [DOT, DOT]) {
        return None;
    }
    Some(units)
}

pub(super) fn encode(original_path: &[u16], size: u64, recycled_at: FileTime) -> Vec<u8> {
    let length = original_path.len() + 1;
    let mut bytes = Vec::with_capacity(HEADER_LEN + length * 2);
    bytes.extend_from_slice(&VERSION.to_le_bytes());
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&recycled_at.0.to_le_bytes());
    bytes.extend_from_slice(&(length as u32).to_le_bytes());
    for unit in original_path.iter().chain(Some(&0)) {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// Strict parse: any length mismatch or missing terminator is malformed.
pub(super) fn decode(bytes: &[u8]) -> Option<IndexEntry> {
    if !(HEADER_LEN..=MAX_RECORD_LEN).contains(&bytes.len()) {
        return None;
    }
    let (header, text) = bytes.split_at(HEADER_LEN);
    let word = |index: usize| {
        let mut value = [0u8; 8];
        value.copy_from_slice(&header[index * 8..index * 8 + 8]);
        u64::from_le_bytes(value)
    };
    let declared_units = u32::from_le_bytes([header[24], header[25], header[26], header[27]]);
    if declared_units == 0 || text.len() != declared_units as usize * 2 {
        return None;
    }
    let mut restore_to: Vec<u16> = (0..text.len())
        .step_by(2)
        .map(|at| u16::from(text[at]) | u16::from(text[at + 1]) << 8)
        .collect();
    if restore_to.pop() != Some(0) || restore_to.contains(&0) {
        return None;
    }
    Some(IndexEntry {
        format: word(0),
        item_bytes: word(1),
        recycled_at: FileTime(word(2)),
        restore_to,
    })
}
