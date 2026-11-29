//! Reads every hardlink name (`$FILE_NAME` attribute) of one file from the MFT.
//!
//! The USN journal reports a removed hardlink name as `HARD_LINK_CHANGE`, not
//! as a delete, so the index cannot tell from the journal alone which names
//! remain. The MFT record is authoritative.

use windows::Win32::Foundation::HANDLE;

use super::{
    fetch_mft_record, read_attr_header, read_frn_le, read_u16_le, resident_attr_value_bounds,
    ATTR_LIST_ENTRY_MIN_SIZE, ATTR_TYPE_ATTRIBUTE_LIST, ATTR_TYPE_END, ATTR_TYPE_FILE_NAME,
    FILE_SIGNATURE, MFT_RECORD_IN_USE, MFT_RECORD_IS_DIRECTORY, OUTPUT_HEADER,
};

/// Files with more extension records than this are left unchanged.
const MAX_EXTENSION_RECORDS: usize = 64;
/// `$FILE_NAME` value: parent reference(8) .. name length at 64, namespace at 65.
const FILE_NAME_HEADER_LEN: usize = 66;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileLink {
    pub parent_frn: u64,
    pub name: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ParsedRecord {
    /// (parent FRN, name, namespace)
    names: Vec<(u64, String, u8)>,
    extension_frns: Vec<u64>,
    /// False when names may live where `FSCTL_GET_NTFS_FILE_RECORD` cannot
    /// reach them (a non-resident `$ATTRIBUTE_LIST`).
    complete: bool,
}

#[derive(Clone, Copy)]
enum RecordKind {
    Base,
    ExtensionOf(u64),
}

/// Namespace priority: Win32+DOS (3) > Win32 (1) > POSIX (0) > DOS (2).
/// Matches the bulk MFT reader so both pick the same display name.
fn namespace_priority(namespace: u8) -> u8 {
    match namespace {
        3 => 4,
        1 => 3,
        0 => 2,
        2 => 1,
        _ => 0,
    }
}

fn parse_file_name(record: &[u8], offset: usize, len: usize) -> Option<(u64, String, u8)> {
    if *record.get(offset + 8)? != 0 {
        return None; // $FILE_NAME is always resident.
    }
    let (start, value_len) = resident_attr_value_bounds(record, offset, len)?;
    if value_len < FILE_NAME_HEADER_LEN {
        return None;
    }
    let parent = read_frn_le(record, start)?;
    let chars = *record.get(start + 64)? as usize;
    let namespace = *record.get(start + 65)?;
    let name_start = start + FILE_NAME_HEADER_LEN;
    let name_end = name_start + chars * 2;
    if chars == 0 || name_end > start + value_len {
        return None;
    }
    let units: Vec<u16> = record[name_start..name_end]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|unit| u16::from_le_bytes(*unit))
        .collect();
    Some((parent, String::from_utf16_lossy(&units), namespace))
}

fn push_extension_frns(list: &[u8], frn: u64, out: &mut Vec<u64>) {
    let mut pos = 0usize;
    while pos + ATTR_LIST_ENTRY_MIN_SIZE <= list.len() {
        let Some((entry_type, entry_len)) = read_attr_header(list, pos) else {
            break;
        };
        let entry_len = entry_len & 0xFFFF; // u16 length; the next field is the name length.
        if entry_len < ATTR_LIST_ENTRY_MIN_SIZE || pos + entry_len > list.len() {
            break;
        }
        if entry_type == ATTR_TYPE_FILE_NAME {
            if let Some(segment) = read_frn_le(list, pos + 16) {
                if segment != frn && !out.contains(&segment) {
                    out.push(segment);
                }
            }
        }
        pos += entry_len;
    }
}

fn parse_record(record: &[u8], frn: u64, kind: RecordKind) -> Option<ParsedRecord> {
    let len = record.len();
    if len < 48 || record[0..4] != FILE_SIGNATURE {
        return None;
    }
    let flags = read_u16_le(record, 0x16)?;
    if flags & MFT_RECORD_IN_USE == 0 {
        return None;
    }
    let base_ref = read_frn_le(record, 0x20)?;
    match kind {
        // A reused slot may now be another file's extension record.
        RecordKind::Base if flags & MFT_RECORD_IS_DIRECTORY != 0 || base_ref != 0 => return None,
        RecordKind::ExtensionOf(base) if base_ref != base => return None,
        _ => {}
    }
    let first_attr = read_u16_le(record, 0x14)? as usize;
    if first_attr < 0x30 || first_attr >= len {
        return None;
    }

    let mut parsed = ParsedRecord {
        complete: true,
        ..ParsedRecord::default()
    };
    let mut offset = first_attr;
    while offset + 16 <= len {
        let (attr_type, attr_len) = read_attr_header(record, offset)?;
        if attr_type == ATTR_TYPE_END {
            break;
        }
        if attr_len == 0 || offset + attr_len > len {
            return None;
        }
        match attr_type {
            ATTR_TYPE_FILE_NAME => {
                if let Some(name) = parse_file_name(record, offset, len) {
                    parsed.names.push(name);
                }
            }
            ATTR_TYPE_ATTRIBUTE_LIST if matches!(kind, RecordKind::Base) => {
                if record[offset + 8] != 0 {
                    parsed.complete = false;
                } else if let Some((start, value_len)) =
                    resident_attr_value_bounds(record, offset, len)
                {
                    push_extension_frns(
                        &record[start..start + value_len],
                        frn,
                        &mut parsed.extension_frns,
                    );
                }
            }
            _ => {}
        }
        offset += attr_len;
    }
    Some(parsed)
}

/// One entry per parent directory, with the best-namespace name for it.
fn merge_links(names: Vec<(u64, String, u8)>) -> Vec<FileLink> {
    let mut best: Vec<(u64, String, u8)> = Vec::with_capacity(names.len());
    for (parent, name, namespace) in names {
        match best.iter_mut().find(|(known, _, _)| *known == parent) {
            Some(entry) if namespace_priority(namespace) > namespace_priority(entry.2) => {
                *entry = (parent, name, namespace);
            }
            Some(_) => {}
            None => best.push((parent, name, namespace)),
        }
    }
    best.sort_unstable_by_key(|(parent, _, _)| *parent);
    best.into_iter()
        .map(|(parent_frn, name, _)| FileLink { parent_frn, name })
        .collect()
}

/// Read the complete set of names of a non-directory file.
/// Returns `None` when the set cannot be read completely; callers then keep
/// the indexed links unchanged rather than guessing.
pub fn read_file_links(volume: HANDLE, frn: u64, record_size: u32) -> Option<Vec<FileLink>> {
    let record_size = record_size as usize;
    let mut buffer = vec![0u8; OUTPUT_HEADER + record_size];
    let len = fetch_mft_record(volume, frn, record_size, &mut buffer).ok()??;
    let base = parse_record(
        &buffer[OUTPUT_HEADER..OUTPUT_HEADER + len],
        frn,
        RecordKind::Base,
    )?;
    if !base.complete || base.extension_frns.len() > MAX_EXTENSION_RECORDS {
        return None;
    }

    let mut names = base.names;
    for segment in base.extension_frns {
        let len = fetch_mft_record(volume, segment, record_size, &mut buffer).ok()??;
        let extension = parse_record(
            &buffer[OUTPUT_HEADER..OUTPUT_HEADER + len],
            segment,
            RecordKind::ExtensionOf(frn),
        )?;
        names.extend(extension.names);
    }

    let links = merge_links(names);
    (!links.is_empty()).then_some(links)
}

#[cfg(test)]
#[path = "file_links_tests.rs"]
mod tests;
