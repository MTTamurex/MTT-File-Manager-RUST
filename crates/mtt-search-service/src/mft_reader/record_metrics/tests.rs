use super::*;

const FRN: u64 = 42;
const CLUSTER: u64 = 4_096;

/// An in-use file record holding `attributes`; `base` is the base record
/// reference of an extension record (0 for a base record).
fn record(base: u64, flags: u16, attributes: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = vec![0u8; 0x38];
    bytes[..4].copy_from_slice(&FILE_SIGNATURE);
    bytes[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
    bytes[0x16..0x18].copy_from_slice(&flags.to_le_bytes());
    bytes[0x20..0x28].copy_from_slice(&base.to_le_bytes());
    for attribute in attributes {
        bytes.extend_from_slice(attribute);
    }
    bytes.extend_from_slice(&ATTR_TYPE_END.to_le_bytes());
    bytes.resize(1_024, 0);
    bytes
}

fn file(attributes: &[Vec<u8>]) -> Vec<u8> {
    record(0, MFT_RECORD_IN_USE, attributes)
}

fn resident(attr_type: u32, value: &[u8]) -> Vec<u8> {
    let mut attr = vec![0u8; 0x18];
    attr[0..4].copy_from_slice(&attr_type.to_le_bytes());
    attr[0x10..0x14].copy_from_slice(&(value.len() as u32).to_le_bytes());
    attr[0x14..0x16].copy_from_slice(&0x18u16.to_le_bytes());
    attr.extend_from_slice(value);
    attr.resize(attr.len().next_multiple_of(8), 0);
    let len = attr.len() as u32;
    attr[4..8].copy_from_slice(&len.to_le_bytes());
    attr
}

fn non_resident(logical: u64, named: bool, lowest_vcn: u64, runs: &[u8]) -> Vec<u8> {
    let mut attr = vec![0u8; 0x48 + runs.len()];
    let len = attr.len() as u32;
    attr[0..4].copy_from_slice(&ATTR_TYPE_DATA.to_le_bytes());
    attr[4..8].copy_from_slice(&len.to_le_bytes());
    attr[8] = 1;
    attr[9] = u8::from(named);
    attr[0x10..0x18].copy_from_slice(&lowest_vcn.to_le_bytes());
    attr[0x20..0x22].copy_from_slice(&0x48u16.to_le_bytes());
    attr[0x30..0x38].copy_from_slice(&logical.to_le_bytes());
    attr[0x48..].copy_from_slice(runs);
    attr
}

/// A resident attribute list naming the records holding `$DATA` extents.
fn attribute_list(data_records: &[u64]) -> Vec<u8> {
    let mut list = Vec::new();
    for (index, &record) in data_records.iter().enumerate() {
        let mut entry = vec![0u8; 32];
        entry[0..4].copy_from_slice(&ATTR_TYPE_DATA.to_le_bytes());
        entry[4..6].copy_from_slice(&32u16.to_le_bytes());
        entry[7] = 0x1A;
        entry[8..16].copy_from_slice(&(index as u64).to_le_bytes());
        // A sequence number in the high bits, as NTFS stores it.
        entry[16..24].copy_from_slice(&(record | (7 << 48)).to_le_bytes());
        list.extend_from_slice(&entry);
    }
    resident(ATTR_TYPE_ATTRIBUTE_LIST, &list)
}

fn no_extensions(_: u64) -> Option<Vec<u8>> {
    panic!("no extension record expected")
}

#[test]
fn resident_data_gives_its_length_without_allocation() {
    let base = file(&[resident(ATTR_TYPE_DATA, &[1; 40])]);
    let metrics = metrics_from_records(FRN, &base, Some(CLUSTER), no_extensions).unwrap();
    assert_eq!(metrics.logical_size, 40);
    assert_eq!(metrics.allocated_size, 0);
}

#[test]
fn an_empty_resident_stream_is_a_measured_empty_file() {
    let base = file(&[resident(ATTR_TYPE_DATA, &[])]);
    let metrics = metrics_from_records(FRN, &base, Some(CLUSTER), no_extensions).unwrap();
    assert_eq!(metrics, FileMetrics::default());
}

#[test]
fn non_resident_data_counts_its_clusters() {
    let base = file(&[non_resident(10_000, false, 0, &[0x11, 3, 1, 0])]);
    let metrics = metrics_from_records(FRN, &base, Some(CLUSTER), no_extensions).unwrap();
    assert_eq!(metrics.logical_size, 10_000);
    assert_eq!(metrics.allocated_size, 3 * CLUSTER);
}

#[test]
fn a_named_stream_adds_allocation_only() {
    let base = file(&[
        non_resident(5_000, false, 0, &[0x11, 2, 1, 0]),
        non_resident(90_000, true, 0, &[0x11, 1, 9, 0]),
    ]);
    let metrics = metrics_from_records(FRN, &base, Some(CLUSTER), no_extensions).unwrap();
    assert_eq!(metrics.logical_size, 5_000);
    assert_eq!(metrics.allocated_size, 3 * CLUSTER);
}

#[test]
fn extents_in_extension_records_are_followed() {
    let base = file(&[attribute_list(&[100, 101, 100])]);
    let mut fetched = Vec::new();
    let metrics = metrics_from_records(FRN, &base, Some(CLUSTER), |frn| {
        fetched.push(frn);
        let extent = match frn {
            100 => non_resident(50_000, false, 0, &[0x11, 4, 1, 0]),
            _ => non_resident(0, false, 4, &[0x11, 2, 20, 0]),
        };
        Some(record(FRN | (3 << 48), MFT_RECORD_IN_USE, &[extent]))
    })
    .unwrap();
    assert_eq!(fetched, vec![100, 101]);
    assert_eq!(metrics.logical_size, 50_000);
    assert_eq!(metrics.allocated_size, 6 * CLUSTER);
}

#[test]
fn an_extension_of_another_file_is_rejected() {
    let base = file(&[attribute_list(&[100])]);
    let metrics = metrics_from_records(FRN, &base, Some(CLUSTER), |_| {
        Some(record(
            FRN + 1,
            MFT_RECORD_IN_USE,
            &[non_resident(50_000, false, 0, &[0x11, 4, 1, 0])],
        ))
    });
    assert!(metrics.is_none());
}

#[test]
fn an_unreadable_extension_is_not_a_measurement() {
    let base = file(&[attribute_list(&[100])]);
    assert!(metrics_from_records(FRN, &base, Some(CLUSTER), |_| None).is_none());
}

#[test]
fn only_continuation_extents_are_not_a_measurement() {
    let base = file(&[non_resident(0, false, 4, &[0x11, 2, 1, 0])]);
    assert!(metrics_from_records(FRN, &base, Some(CLUSTER), no_extensions).is_none());
}

#[test]
fn directories_free_extension_and_non_resident_lists_are_refused() {
    let data = resident(ATTR_TYPE_DATA, &[1; 8]);
    let data = std::slice::from_ref(&data);
    let directory = record(0, MFT_RECORD_IN_USE | MFT_RECORD_IS_DIRECTORY, data);
    let free = record(0, 0, data);
    let extension = record(7, MFT_RECORD_IN_USE, data);
    let mut list = attribute_list(&[100]);
    list[8] = 1;
    let non_resident_list = file(&[list]);
    for base in [directory, free, extension, non_resident_list] {
        assert!(metrics_from_records(FRN, &base, Some(CLUSTER), no_extensions).is_none());
    }
    assert!(metrics_from_records(FRN, b"BAAD", Some(CLUSTER), no_extensions).is_none());
}
