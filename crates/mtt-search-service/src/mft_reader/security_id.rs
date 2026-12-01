//! Reads a directory's NTFS security id from `$STANDARD_INFORMATION`.
//!
//! Every file that shares one security descriptor shares one id in `$Secure`,
//! so access can be decided once per id instead of once per directory.

use windows::Win32::Foundation::HANDLE;

use super::{
    fetch_mft_record, read_attr_header, read_u16_le, read_u32_le, resident_attr_value_bounds,
    ATTR_TYPE_END, ATTR_TYPE_STANDARD_INFORMATION, FILE_SIGNATURE, MFT_RECORD_IN_USE,
    MFT_RECORD_IS_DIRECTORY, OUTPUT_HEADER,
};

/// `$STANDARD_INFORMATION` value: the NTFS 3.0+ layout holds the security id
/// at 0x34. Older 48-byte values have none.
const SECURITY_ID_OFFSET: usize = 0x34;

/// Security id in a resident `$STANDARD_INFORMATION` value at `start`.
pub(super) fn from_standard_info(record: &[u8], start: usize, value_len: usize) -> Option<u32> {
    if value_len < SECURITY_ID_OFFSET + 4 {
        return None;
    }
    read_u32_le(record, start + SECURITY_ID_OFFSET).filter(|&id| id != 0)
}

pub(super) fn parse_security_id(record: &[u8]) -> Option<u32> {
    let len = record.len();
    if len < 48 || record[0..4] != FILE_SIGNATURE {
        return None;
    }
    let flags = read_u16_le(record, 0x16)?;
    if flags & MFT_RECORD_IN_USE == 0 || flags & MFT_RECORD_IS_DIRECTORY == 0 {
        return None;
    }
    let mut offset = read_u16_le(record, 0x14)? as usize;
    while offset + 16 <= len {
        let (attr_type, attr_len) = read_attr_header(record, offset)?;
        if attr_type == ATTR_TYPE_END || attr_len == 0 || offset + attr_len > len {
            return None;
        }
        if attr_type == ATTR_TYPE_STANDARD_INFORMATION {
            if *record.get(offset + 8)? != 0 {
                return None;
            }
            let (start, value_len) = resident_attr_value_bounds(record, offset, len)?;
            return from_standard_info(record, start, value_len);
        }
        offset += attr_len;
    }
    None
}

/// Security id of directory `frn`, or `None` when it cannot be read.
pub fn read_dir_security_id(volume: HANDLE, frn: u64, record_size: u32) -> Option<u32> {
    let record_size = record_size as usize;
    let mut buffer = vec![0u8; OUTPUT_HEADER + record_size];
    let len = fetch_mft_record(volume, frn, record_size, &mut buffer).ok()??;
    parse_security_id(&buffer[OUTPUT_HEADER..OUTPUT_HEADER + len])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(flags: u16, standard_info_len: usize, security_id: u32) -> Vec<u8> {
        const FIRST_ATTR: usize = 0x38;
        let mut record = vec![0u8; 1024];
        record[0..4].copy_from_slice(&FILE_SIGNATURE);
        record[0x14..0x16].copy_from_slice(&(FIRST_ATTR as u16).to_le_bytes());
        record[0x16..0x18].copy_from_slice(&flags.to_le_bytes());
        let header = 0x18;
        let attr_len = (header + standard_info_len).next_multiple_of(8);
        let attr = &mut record[FIRST_ATTR..FIRST_ATTR + attr_len];
        attr[0..4].copy_from_slice(&ATTR_TYPE_STANDARD_INFORMATION.to_le_bytes());
        attr[4..8].copy_from_slice(&(attr_len as u32).to_le_bytes());
        attr[0x10..0x14].copy_from_slice(&(standard_info_len as u32).to_le_bytes());
        attr[0x14..0x16].copy_from_slice(&(header as u16).to_le_bytes());
        if standard_info_len >= SECURITY_ID_OFFSET + 4 {
            let at = header + SECURITY_ID_OFFSET;
            attr[at..at + 4].copy_from_slice(&security_id.to_le_bytes());
        }
        let end = FIRST_ATTR + attr_len;
        record[end..end + 4].copy_from_slice(&ATTR_TYPE_END.to_le_bytes());
        record
    }

    const DIR: u16 = MFT_RECORD_IN_USE | MFT_RECORD_IS_DIRECTORY;

    #[test]
    fn reads_the_security_id_of_a_directory() {
        assert_eq!(parse_security_id(&record(DIR, 72, 0x1234)), Some(0x1234));
    }

    /// Adds a resident `$FILE_NAME` (parent 5) after `$STANDARD_INFORMATION`.
    fn named(mut record: Vec<u8>, name: &str) -> Vec<u8> {
        let end = record
            .windows(4)
            .rposition(|bytes| bytes == ATTR_TYPE_END.to_le_bytes())
            .unwrap();
        let units: Vec<u16> = name.encode_utf16().collect();
        let value_len = 66 + units.len() * 2;
        let attr_len = (0x18 + value_len).next_multiple_of(8);
        let mut attr = vec![0u8; attr_len];
        attr[0..4].copy_from_slice(&super::super::ATTR_TYPE_FILE_NAME.to_le_bytes());
        attr[4..8].copy_from_slice(&(attr_len as u32).to_le_bytes());
        attr[0x10..0x14].copy_from_slice(&(value_len as u32).to_le_bytes());
        attr[0x14..0x16].copy_from_slice(&0x18u16.to_le_bytes());
        let value = &mut attr[0x18..];
        value[0..8].copy_from_slice(&5u64.to_le_bytes());
        value[64] = units.len() as u8;
        value[65] = 1;
        for (i, unit) in units.iter().enumerate() {
            value[66 + i * 2..68 + i * 2].copy_from_slice(&unit.to_le_bytes());
        }
        record[end..end + attr_len].copy_from_slice(&attr);
        record[end + attr_len..end + attr_len + 4].copy_from_slice(&ATTR_TYPE_END.to_le_bytes());
        record
    }

    #[test]
    fn full_scan_keeps_directory_security_ids() {
        use crate::file_index::VolumeIndex;
        use std::collections::HashMap;

        let mut index = VolumeIndex::empty('C');
        let (mut sizes, mut parents, mut rechecks) = (HashMap::new(), HashMap::new(), Vec::new());
        for (frn, flags, id) in [(40, DIR, 0x77), (41, MFT_RECORD_IN_USE, 0x78)] {
            let bytes = named(record(flags, 72, id), "entry");
            super::super::parse_mft_record_bulk(
                &bytes,
                1024,
                frn,
                super::super::BulkParseState {
                    index: &mut index,
                    extension_sizes: &mut sizes,
                    extension_parents: &mut parents,
                    size_recheck_candidates: &mut rechecks,
                    cluster_size: 4096,
                },
            );
        }
        assert!(index.records.get(&40).is_some() && index.records.get(&41).is_some());
        assert_eq!(index.dir_security_ids, HashMap::from([(40, 0x77)]));
    }

    #[test]
    fn files_unused_records_and_legacy_values_have_no_id() {
        assert_eq!(parse_security_id(&record(MFT_RECORD_IN_USE, 72, 7)), None);
        assert_eq!(
            parse_security_id(&record(MFT_RECORD_IS_DIRECTORY, 72, 7)),
            None
        );
        assert_eq!(parse_security_id(&record(DIR, 48, 7)), None);
        assert_eq!(parse_security_id(&record(DIR, 72, 0)), None);
    }
}
