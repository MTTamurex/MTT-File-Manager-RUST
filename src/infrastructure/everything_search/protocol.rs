// Everything SDK: EVERYTHING_IPC_QUERY2W / EVERYTHING_IPC_LIST2.
// https://www.voidtools.com/support/everything/sdk/
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern};

pub(super) const QUERY2_W: usize = 18;
pub(super) const GET_MAJOR_VERSION: usize = 0;
pub(super) const GET_MINOR_VERSION: usize = 1;
pub(super) const IS_DB_LOADED: usize = 401;
const FULL_PATH_AND_FILE_NAME: u32 = 4;
const SIZE: u32 = 0x0000_0010;
const DATE_CREATED: u32 = 0x0000_0020;
const REQUEST_FLAGS: u32 = FULL_PATH_AND_FILE_NAME | SIZE;
fn request_flags(created: bool) -> u32 {
    if created {
        REQUEST_FLAGS | DATE_CREATED
    } else {
        REQUEST_FLAGS
    }
}
const ITEM_FOLDER: u32 = 1;
const NAME_ASCENDING: u32 = 1;
const REGEX: u32 = 0x0000_0008;
const HEADER_LEN: usize = 20;
const ITEM_LEN: usize = 8;
pub(super) const BATCH_SIZE: u32 = 1_024;
pub(super) const MAX_BATCH_SIZE: u32 = 16 * BATCH_SIZE;
pub(super) const MAX_REPLY_BYTES: usize = 8 * 1024 * 1024;

pub(super) struct Entry {
    pub path: OsString,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub created: Option<u64>,
}

pub(super) struct Batch {
    pub entries: Vec<Entry>,
    pub has_more: bool,
    /// Everything's count of all results for the query.
    pub total: u32,
}

pub(super) fn encode_query(
    hwnd: u32,
    reply_id: u32,
    query: SearchPattern<'_>,
    offset: u32,
    count: u32,
    created: bool,
) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(30 + query.text.len() * 2);
    let search_flags = match query.mode {
        SearchMode::Text => 0,
        SearchMode::Regex => REGEX,
    };
    for word in [
        hwnd,
        reply_id,
        search_flags, // match filenames, case insensitive by default
        offset,
        count,
        request_flags(created),
        NAME_ASCENDING,
    ] {
        bytes.extend(word.to_le_bytes());
    }
    for unit in query.text.encode_utf16().chain(std::iter::once(0)) {
        bytes.extend(unit.to_le_bytes());
    }
    bytes
}

pub(super) fn decode_batch(
    bytes: &[u8],
    requested_offset: u32,
    requested_count: u32,
    created: bool,
) -> Option<Batch> {
    let word = |offset: usize| {
        Some(u32::from_le_bytes(
            bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let total = word(0)?;
    let count = word(4)?;
    let offset = word(8)?;
    let flags = word(12)?;
    let sort = word(16)?;
    if count == 0 && requested_offset >= total {
        return Some(Batch {
            entries: Vec::new(),
            has_more: false,
            total,
        });
    }
    let next = offset.checked_add(count)?;
    if offset != requested_offset
        || count == 0
        || count > requested_count
        || next > total
        || flags != request_flags(created)
        || sort != NAME_ASCENDING
    {
        return None;
    }
    let table_end = HEADER_LEN + count as usize * ITEM_LEN;
    bytes.get(..table_end)?;
    let mut remaining = bytes.len() - table_end;
    let mut entries = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        let item_offset = HEADER_LEN + index * ITEM_LEN;
        let item_flags = word(item_offset)?;
        let start = word(item_offset + 4)? as usize;
        if start < table_end {
            return None;
        }
        let length = word(start)? as usize;
        if length > 32_767 {
            return None;
        }
        remaining = remaining.checked_sub(6 + length * 2 + 8 + usize::from(created) * 8)?;
        let text_start = start.checked_add(4)?;
        let text_end = text_start.checked_add(length.checked_mul(2)?)?;
        let text = bytes.get(text_start..text_end)?;
        let size_start = text_end.checked_add(2)?;
        if bytes.get(text_end..size_start)? != [0, 0] {
            return None;
        }
        let size = i64::from_le_bytes(
            bytes
                .get(size_start..size_start.checked_add(8)?)?
                .try_into()
                .ok()?,
        );
        let created = if created {
            let start = size_start.checked_add(8)?;
            u64::from_le_bytes(bytes.get(start..start.checked_add(8)?)?.try_into().ok()?)
                .checked_sub(116_444_736_000_000_000)
                .map(|ticks| ticks / 10_000_000)
        } else {
            None
        };
        let units: Vec<_> = text
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        // Keep the original Windows path for pagination even if it cannot
        // be represented in a search result.
        entries.push(Entry {
            path: OsString::from_wide(&units),
            is_dir: item_flags & ITEM_FOLDER != 0,
            size: u64::try_from(size).ok(),
            created,
        });
    }
    Some(Batch {
        entries,
        has_more: next < total,
        total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regex_query_enables_the_ipc_flag_and_preserves_the_pattern() {
        let text = r"(?i)^café (report|notes) \(\d+\)\.pdf$";
        let regex = SearchPattern {
            text,
            mode: SearchMode::Regex,
        };
        let encoded = encode_query(1, 2, regex, 10, BATCH_SIZE, false);
        assert_eq!(&encoded[8..12], &REGEX.to_le_bytes());
        assert_eq!(
            encoded[28..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect::<Vec<_>>(),
            text.encode_utf16()
                .chain(std::iter::once(0))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            &encode_query(1, 2, text.into(), 10, BATCH_SIZE, false)[8..12],
            &[0; 4]
        );
    }

    #[test]
    fn bounded_unicode_reply_distinguishes_end_from_bad_data() {
        let mut bytes = Vec::new();
        for word in [3u32, 1, 1, REQUEST_FLAGS, NAME_ASCENDING, 0, 28, 8] {
            bytes.extend(word.to_le_bytes());
        }
        for unit in r"C:\aé.txt".encode_utf16().chain(std::iter::once(0)) {
            bytes.extend(unit.to_le_bytes());
        }
        // The length field excludes the terminating NUL.
        bytes[28..32].copy_from_slice(&9u32.to_le_bytes());
        bytes.extend(42i64.to_le_bytes());
        let batch = decode_batch(&bytes, 1, BATCH_SIZE, false).unwrap();
        assert!(batch.has_more);
        assert_eq!(batch.total, 3);
        assert_eq!(batch.entries.len(), 1);
        assert_eq!(batch.entries[0].path, OsString::from(r"C:\aé.txt"));
        assert_eq!(batch.entries[0].size, Some(42));
        assert!(!batch.entries[0].is_dir);
        assert!(decode_batch(&bytes, 0, BATCH_SIZE, false).is_none());
        assert!(decode_batch(&bytes[..bytes.len() - 1], 1, BATCH_SIZE, false).is_none());
        assert!(decode_batch(&[0; HEADER_LEN], 0, BATCH_SIZE, false)
            .unwrap()
            .entries
            .is_empty());

        bytes[HEADER_LEN..HEADER_LEN + 4].copy_from_slice(&ITEM_FOLDER.to_le_bytes());
        let size_start = bytes.len() - 8;
        bytes[size_start..].copy_from_slice(&(-1i64).to_le_bytes());
        let batch = decode_batch(&bytes, 1, BATCH_SIZE, false).unwrap();
        assert!(batch.entries[0].is_dir);
        assert_eq!(batch.entries[0].size, None);

        bytes[12..16].copy_from_slice(&request_flags(true).to_le_bytes());
        bytes.extend((116_444_736_000_000_000u64 + 42 * 10_000_000).to_le_bytes());
        assert_eq!(
            decode_batch(&bytes, 1, BATCH_SIZE, true).unwrap().entries[0].created,
            Some(42)
        );
    }
}
