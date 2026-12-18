use serde::{Deserialize, Serialize};

use super::MAX_QUERY_TEXT_LEN;

/// Even 32 maximum-length paths fit the service's 64 KiB request limit.
pub const MAX_FOLDER_SIZE_BATCH: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderMeasurement {
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
}

fn component(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with([' ', '.'])
        && !name.contains(['\\', '/', ':', '\0', '*', '?', '"', '<', '>', '|'])
}

fn valid_parent(parent: &str) -> bool {
    let bytes = parent.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1..3) == Some(b":\\")
        && parent.len() <= MAX_QUERY_TEXT_LEN
        && (parent.len() == 3 || parent[3..].split('\\').all(component))
}

fn valid_child(parent: &str, name: &str) -> bool {
    component(name)
        && parent.len() + usize::from(parent.len() > 3) + name.len() <= MAX_QUERY_TEXT_LEN
}

/// Whether `name` under `parent` can be part of a batch. Clients group only
/// such rows, so one unusual sibling cannot make the whole request invalid.
pub fn fits_folder_size_batch(parent: &str, name: &str) -> bool {
    valid_parent(parent) && valid_child(parent, name)
}

pub(super) fn validate(parent: &str, names: &[String]) -> Result<(), String> {
    if !valid_parent(parent)
        || !(1..=MAX_FOLDER_SIZE_BATCH).contains(&names.len())
        || names.iter().any(|name| !valid_child(parent, name))
    {
        return Err("Invalid folder size batch".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decode_message, encode_message, SearchRequest, SearchResponse};

    #[test]
    fn session_negotiation_appends_to_the_existing_wire_format() {
        let request = encode_message(&SearchRequest::OpenFolderSizeSession).unwrap();
        let response = encode_message(&SearchResponse::FolderSizeSessionReady).unwrap();
        assert_eq!(&request[4..], &15u32.to_le_bytes());
        assert_eq!(&response[4..], &12u32.to_le_bytes());
        assert!(matches!(
            decode_message(&request[4..]),
            Ok(SearchRequest::OpenFolderSizeSession)
        ));
        assert!(matches!(
            decode_message(&response[4..]),
            Ok(SearchResponse::FolderSizeSessionReady)
        ));
    }

    #[test]
    fn round_trip_keeps_empty_and_unresolved_slots_distinct() {
        let request = SearchRequest::FolderSizeBatch {
            parent: r"C:\".into(),
            names: vec!["empty".into(), "other".into()],
        };
        let bytes = encode_message(&request).unwrap();
        assert_eq!(&bytes[4..8], &14u32.to_le_bytes());
        let decoded: SearchRequest = decode_message(&bytes[4..]).unwrap();
        decoded.validate().unwrap();
        assert!(
            matches!(decoded, SearchRequest::FolderSizeBatch { names, .. }
            if names == ["empty", "other"])
        );
        let empty = FolderMeasurement {
            bytes: 0,
            files: 0,
            folders: 0,
        };
        let response = SearchResponse::FolderSizeBatch(vec![Some(empty), None]);
        let bytes = encode_message(&response).unwrap();
        assert_eq!(&bytes[4..8], &11u32.to_le_bytes());
        let decoded: SearchResponse = decode_message(&bytes[4..]).unwrap();
        decoded.validate().unwrap();
        assert!(matches!(decoded, SearchResponse::FolderSizeBatch(slots)
            if slots == [Some(empty), None]));
    }

    #[test]
    fn maximum_request_fits_a_single_pipe_message() {
        let request = SearchRequest::FolderSizeBatch {
            parent: r"D:\".into(),
            names: vec!["x".repeat(MAX_QUERY_TEXT_LEN - 3); MAX_FOLDER_SIZE_BATCH],
        };
        request.validate().unwrap();
        assert!(encode_message(&request).unwrap().len() <= 64 * 1024);
    }

    #[test]
    fn only_bounded_direct_children_of_drive_paths_are_allowed() {
        let parent = r"D:\Data";
        for name in [
            "",
            ".",
            "..",
            "x.",
            "x ",
            "x\0",
            "a/b",
            r"a\b",
            "x:stream",
            r"C:\Other",
        ] {
            assert!(validate(parent, &[name.into()]).is_err());
        }
        for root in [
            "",
            "D:",
            "D:relative",
            r"\\host\share",
            r"D:\..\Data",
            r"D:\a\\b",
        ] {
            assert!(validate(root, &["child".into()]).is_err());
        }
        assert!(validate(parent, &["pasta 1".into(), "資料".into()]).is_ok());
        assert!(fits_folder_size_batch(parent, "資料"));
        for (root, name) in [(parent, "x."), (parent, "a:b"), (r"\\host\share", "child")] {
            assert!(!fits_folder_size_batch(root, name));
        }
        assert!(fits_folder_size_batch(
            r"D:\",
            &"x".repeat(MAX_QUERY_TEXT_LEN - 3)
        ));
        assert!(!fits_folder_size_batch(
            parent,
            &"x".repeat(MAX_QUERY_TEXT_LEN)
        ));
        assert!(validate(parent, &["x".repeat(MAX_QUERY_TEXT_LEN)]).is_err());
        for count in [0, MAX_FOLDER_SIZE_BATCH + 1] {
            assert!(validate(parent, &vec!["x".into(); count]).is_err());
            assert!(SearchResponse::FolderSizeBatch(vec![None; count])
                .validate()
                .is_err());
        }
    }
}
