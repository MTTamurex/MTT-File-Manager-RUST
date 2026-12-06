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

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Record {
    pub(super) version: u64,
    pub(super) size: u64,
    pub(super) deleted: u64,
    /// Original path without its terminator.
    pub(super) path: Vec<u16>,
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

pub(super) fn encode(original_path: &[u16], size: u64, deleted: u64) -> Vec<u8> {
    let length = original_path.len() + 1;
    let mut bytes = Vec::with_capacity(HEADER_LEN + length * 2);
    bytes.extend_from_slice(&VERSION.to_le_bytes());
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&deleted.to_le_bytes());
    bytes.extend_from_slice(&(length as u32).to_le_bytes());
    for unit in original_path.iter().chain(Some(&0)) {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// Strict parse: any length mismatch or missing terminator is malformed.
pub(super) fn decode(bytes: &[u8]) -> Option<Record> {
    if bytes.len() < HEADER_LEN || bytes.len() > MAX_RECORD_LEN {
        return None;
    }
    let u64_at = |offset: usize| u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap());
    let length = u32::from_le_bytes(bytes[24..28].try_into().unwrap()) as usize;
    if length == 0 || bytes.len() != HEADER_LEN + length * 2 {
        return None;
    }
    let mut path: Vec<u16> = bytes[HEADER_LEN..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    if path.pop() != Some(0) || path.contains(&0) {
        return None;
    }
    Some(Record {
        version: u64_at(0),
        size: u64_at(8),
        deleted: u64_at(16),
        path,
    })
}

/// Current UTC time as FILETIME (100 ns intervals since 1601-01-01).
pub(super) fn now_filetime() -> u64 {
    const UNIX_EPOCH_AS_FILETIME: u64 = 116_444_736_000_000_000;
    let since_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    UNIX_EPOCH_AS_FILETIME + (since_unix.as_nanos() / 100) as u64
}
