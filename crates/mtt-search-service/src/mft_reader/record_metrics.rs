//! File metrics read from the file's MFT records instead of an open handle.
//!
//! The service opens files by id to read their stream metrics, which the
//! file's own DACL may deny: folders that grant access only to their user
//! hold no entry for the service account. The MFT records come through the
//! volume handle, which no file ACL restricts, and give the same values the
//! raw MFT pass assigns, so a size refresh is never refused by permissions.

use super::{
    extract_data_metrics_at, read_attr_header, read_frn_le, read_u16_le, read_u32_le, read_u64_le,
    resident_attr_value_bounds, FileMetrics, ATTR_LIST_ENTRY_MIN_SIZE, ATTR_TYPE_ATTRIBUTE_LIST,
    ATTR_TYPE_DATA, ATTR_TYPE_END, FILE_SIGNATURE, MFT_RECORD_IN_USE, MFT_RECORD_IS_DIRECTORY,
};

#[cfg(test)]
mod tests;

/// Extension records followed for one file. A file needing more is so
/// fragmented that its attribute list is no longer resident, which these
/// records cannot follow anyway.
const MAX_EXTENSION_RECORDS: usize = 64;

/// Metrics of file `frn` from its base record and the extension records its
/// resident `$ATTRIBUTE_LIST` names, fetched with `fetch_extension`. `None`
/// when the record is not an in-use file, an extension does not belong to
/// it, or the first extent of the unnamed data stream was not found.
pub(super) fn metrics_from_records(
    frn: u64,
    base: &[u8],
    cluster_size: Option<u64>,
    mut fetch_extension: impl FnMut(u64) -> Option<Vec<u8>>,
) -> Option<FileMetrics> {
    let flags = record_flags(base)?;
    if flags & MFT_RECORD_IS_DIRECTORY != 0 || read_u64_le(base, 0x20)? != 0 {
        return None;
    }

    let mut totals = DataTotals::default();
    let mut extensions = Vec::new();
    for (attr_type, offset) in attributes(base) {
        match attr_type {
            ATTR_TYPE_DATA => totals.add(base, offset, cluster_size)?,
            ATTR_TYPE_ATTRIBUTE_LIST => {
                if base[offset + 8] != 0 {
                    // Non-resident: its contents are not in any record.
                    return None;
                }
                let (start, length) = resident_attr_value_bounds(base, offset, base.len())?;
                data_extensions(&base[start..start + length], frn, &mut extensions);
            }
            _ => {}
        }
    }

    if extensions.len() > MAX_EXTENSION_RECORDS {
        return None;
    }
    for extension_frn in extensions {
        let record = fetch_extension(extension_frn)?;
        record_flags(&record)?;
        if read_frn_le(&record, 0x20)? != frn {
            return None;
        }
        for (attr_type, offset) in attributes(&record) {
            if attr_type == ATTR_TYPE_DATA {
                totals.add(&record, offset, cluster_size)?;
            }
        }
    }

    totals.saw_unnamed_start.then_some(totals.metrics)
}

#[derive(Default)]
struct DataTotals {
    metrics: FileMetrics,
    saw_unnamed_start: bool,
}

impl DataTotals {
    fn add(&mut self, record: &[u8], offset: usize, cluster_size: Option<u64>) -> Option<()> {
        let (metrics, unnamed) =
            extract_data_metrics_at(record, offset, record.len(), cluster_size)?;
        let resident = record[offset + 8] == 0;
        if unnamed && (resident || read_u64_le(record, offset + 0x10)? == 0) {
            self.saw_unnamed_start = true;
        }
        self.metrics.merge(metrics);
        Some(())
    }
}

/// The header flags of an in-use `FILE` record.
fn record_flags(record: &[u8]) -> Option<u16> {
    if record.get(..4)? != FILE_SIGNATURE {
        return None;
    }
    let flags = read_u16_le(record, 0x16)?;
    (flags & MFT_RECORD_IN_USE != 0).then_some(flags)
}

/// `(type, offset)` of each well-formed attribute of `record`.
fn attributes(record: &[u8]) -> impl Iterator<Item = (u32, usize)> + '_ {
    let first = read_u16_le(record, 0x14)
        .map(usize::from)
        .filter(|&offset| offset >= 0x30);
    let mut offset = first.unwrap_or(record.len());
    std::iter::from_fn(move || {
        if offset + 16 > record.len() {
            return None;
        }
        let (attr_type, attr_len) = read_attr_header(record, offset)?;
        if attr_type == ATTR_TYPE_END || attr_len == 0 || offset + attr_len > record.len() {
            return None;
        }
        let current = offset;
        offset += attr_len;
        Some((attr_type, current))
    })
}

/// Records other than `frn` holding any extent of any `$DATA` stream, in
/// list order, each once.
fn data_extensions(list: &[u8], frn: u64, out: &mut Vec<u64>) {
    let mut pos = 0;
    while pos + ATTR_LIST_ENTRY_MIN_SIZE <= list.len() {
        let (Some(entry_type), Some(entry_len)) =
            (read_u32_le(list, pos), read_u16_le(list, pos + 4))
        else {
            break;
        };
        let entry_len = usize::from(entry_len);
        if entry_len < ATTR_LIST_ENTRY_MIN_SIZE || pos + entry_len > list.len() {
            break;
        }
        if entry_type == ATTR_TYPE_DATA {
            if let Some(record) = read_frn_le(list, pos + 16) {
                if record != frn && !out.contains(&record) {
                    out.push(record);
                }
            }
        }
        pos += entry_len;
    }
}
