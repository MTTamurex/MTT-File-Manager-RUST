use super::*;

const RECORD_SIZE: usize = 1024;
const FIRST_ATTR: usize = 0x38;

fn file_name_attr(parent: u64, name: &str, namespace: u8) -> Vec<u8> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let mut value = vec![0u8; FILE_NAME_HEADER_LEN];
    value[0..8].copy_from_slice(&(parent | (1u64 << 48)).to_le_bytes());
    value[64] = units.len() as u8;
    value[65] = namespace;
    for unit in units {
        value.extend_from_slice(&unit.to_le_bytes());
    }
    resident_attr(ATTR_TYPE_FILE_NAME, &value)
}

fn resident_attr(attr_type: u32, value: &[u8]) -> Vec<u8> {
    let header_len = 0x18;
    let len = (header_len + value.len()).next_multiple_of(8);
    let mut attr = vec![0u8; len];
    attr[0..4].copy_from_slice(&attr_type.to_le_bytes());
    attr[4..8].copy_from_slice(&(len as u32).to_le_bytes());
    attr[0x10..0x14].copy_from_slice(&(value.len() as u32).to_le_bytes());
    attr[0x14..0x16].copy_from_slice(&(header_len as u16).to_le_bytes());
    attr[header_len..header_len + value.len()].copy_from_slice(value);
    attr
}

fn attribute_list_entry(attr_type: u32, segment: u64) -> Vec<u8> {
    let mut entry = vec![0u8; 32];
    entry[0..4].copy_from_slice(&attr_type.to_le_bytes());
    entry[4..6].copy_from_slice(&32u16.to_le_bytes());
    entry[7] = 0x1A; // name offset: must not leak into the entry length
    entry[16..24].copy_from_slice(&segment.to_le_bytes());
    entry
}

fn record(flags: u16, base: u64, attrs: &[Vec<u8>]) -> Vec<u8> {
    let mut record = vec![0u8; RECORD_SIZE];
    record[0..4].copy_from_slice(&FILE_SIGNATURE);
    record[0x14..0x16].copy_from_slice(&(FIRST_ATTR as u16).to_le_bytes());
    record[0x16..0x18].copy_from_slice(&flags.to_le_bytes());
    record[0x20..0x28].copy_from_slice(&base.to_le_bytes());
    let mut offset = FIRST_ATTR;
    for attr in attrs {
        record[offset..offset + attr.len()].copy_from_slice(attr);
        offset += attr.len();
    }
    record[offset..offset + 4].copy_from_slice(&ATTR_TYPE_END.to_le_bytes());
    record
}

#[test]
fn base_record_lists_every_hardlink_parent() {
    let base = record(
        MFT_RECORD_IN_USE,
        0,
        &[
            file_name_attr(10, "file.txt", 1),
            file_name_attr(10, "FILE~1.TXT", 2),
            file_name_attr(11, "copy.txt", 3),
        ],
    );
    let parsed = parse_record(&base, 40, RecordKind::Base).unwrap();
    assert!(parsed.complete);
    assert_eq!(
        merge_links(parsed.names),
        vec![
            FileLink {
                parent_frn: 10,
                name: "file.txt".into(),
            },
            FileLink {
                parent_frn: 11,
                name: "copy.txt".into(),
            },
        ]
    );
}

#[test]
fn directories_and_unused_records_are_rejected() {
    let dir = record(
        MFT_RECORD_IN_USE | MFT_RECORD_IS_DIRECTORY,
        0,
        &[file_name_attr(10, "folder", 1)],
    );
    assert!(parse_record(&dir, 40, RecordKind::Base).is_none());

    let unused = record(0, 0, &[file_name_attr(10, "file.txt", 1)]);
    assert!(parse_record(&unused, 40, RecordKind::Base).is_none());

    let extension = record(MFT_RECORD_IN_USE, 39, &[file_name_attr(10, "file.txt", 1)]);
    assert!(parse_record(&extension, 40, RecordKind::Base).is_none());
}

#[test]
fn resident_attribute_list_yields_extension_records() {
    let mut list = attribute_list_entry(ATTR_TYPE_FILE_NAME, 40);
    list.extend(attribute_list_entry(ATTR_TYPE_FILE_NAME, 77));
    list.extend(attribute_list_entry(super::super::ATTR_TYPE_DATA, 78));
    let base = record(
        MFT_RECORD_IN_USE,
        0,
        &[
            resident_attr(ATTR_TYPE_ATTRIBUTE_LIST, &list),
            file_name_attr(10, "file.txt", 1),
        ],
    );
    let parsed = parse_record(&base, 40, RecordKind::Base).unwrap();
    assert!(parsed.complete);
    assert_eq!(parsed.extension_frns, vec![77]);
}

#[test]
fn non_resident_attribute_list_marks_links_incomplete() {
    let mut list_attr = resident_attr(ATTR_TYPE_ATTRIBUTE_LIST, &[0u8; 8]);
    list_attr[8] = 1;
    let base = record(
        MFT_RECORD_IN_USE,
        0,
        &[list_attr, file_name_attr(10, "file.txt", 1)],
    );
    assert!(!parse_record(&base, 40, RecordKind::Base).unwrap().complete);
}

#[test]
fn extension_record_must_belong_to_the_base_file() {
    let extension = record(MFT_RECORD_IN_USE, 40, &[file_name_attr(12, "far.txt", 1)]);
    let parsed = parse_record(&extension, 77, RecordKind::ExtensionOf(40)).unwrap();
    assert_eq!(parsed.names, vec![(12, "far.txt".to_string(), 1)]);
    assert!(parse_record(&extension, 77, RecordKind::ExtensionOf(41)).is_none());
}
