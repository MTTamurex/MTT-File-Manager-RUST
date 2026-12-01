//! Reads every directory's security id in one sequential pass over the MFT.
//!
//! Reading one record per directory (`FSCTL_GET_NTFS_FILE_RECORD`) seeks for
//! each directory; on large hard disks that takes hours. A sequential read of
//! the whole MFT costs about as much as the size pass of an index load.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{ReadFile, SetFilePointerEx, FILE_BEGIN};

use super::security_id::parse_security_id;
use super::{apply_fixup, get_mft_data_runs, query_mft_geometry};

const CHUNK_BYTES: usize = 16 * 1024 * 1024;

/// (directory FRN, security id) of every directory whose id is readable.
/// `on_progress(records_read, total_records)` is called every chunk.
pub fn read_dir_security_ids_sequential(
    drive_letter: char,
    mut on_progress: impl FnMut(u64, u64),
    should_stop: impl Fn() -> bool,
) -> Result<Vec<(u64, u32)>, String> {
    let volume = crate::usn_journal::open_volume(drive_letter)?;
    let result = read_with(volume, &mut on_progress, &should_stop);
    crate::usn_journal::close_volume(volume);
    result
}

fn read_with(
    volume: HANDLE,
    on_progress: &mut impl FnMut(u64, u64),
    should_stop: &impl Fn() -> bool,
) -> Result<Vec<(u64, u32)>, String> {
    let geo = query_mft_geometry(volume)?;
    let record_size = geo.bytes_per_file_record as usize;
    let cluster_size = geo.bytes_per_cluster as usize;
    if record_size == 0 || cluster_size == 0 {
        return Err("invalid MFT geometry".to_string());
    }
    let total_records = geo.mft_valid_data_length as u64 / record_size as u64;
    let data_runs = get_mft_data_runs(volume, &geo)?;
    let chunk_bytes = (CHUNK_BYTES / cluster_size).max(1) * cluster_size;
    let mut buffer = vec![0u8; chunk_bytes];
    let mut ids = Vec::new();
    let mut records = RecordSplitter::new(record_size);

    on_progress(0, total_records);
    for &(lcn, clusters) in &data_runs {
        if records.next_frn >= total_records {
            break;
        }
        let offset = lcn as u64 * cluster_size as u64;
        unsafe { SetFilePointerEx(volume, offset as i64, None, FILE_BEGIN) }
            .map_err(|error| format!("MFT seek failed: {error}"))?;
        let mut remaining = clusters * cluster_size as u64;
        while remaining > 0 && records.next_frn < total_records {
            if should_stop() {
                return Err("security id scan stopped".to_string());
            }
            let to_read = (remaining as usize).min(chunk_bytes);
            let mut read = 0u32;
            unsafe { ReadFile(volume, Some(&mut buffer[..to_read]), Some(&mut read), None) }
                .map_err(|error| format!("MFT read failed: {error}"))?;
            if read as usize != to_read {
                return Err("MFT read was short".to_string());
            }
            records.feed(&mut buffer[..to_read], |frn, record| {
                if frn < total_records && apply_fixup(record) {
                    if let Some(id) = parse_security_id(record) {
                        ids.push((frn, id));
                    }
                }
            });
            remaining -= to_read as u64;
            on_progress(records.next_frn.min(total_records), total_records);
        }
    }
    if records.next_frn < total_records {
        return Err("MFT ended before all records were read".to_string());
    }
    Ok(ids)
}

/// Cuts MFT bytes into numbered records. A record split between two data
/// runs (clusters smaller than records) is joined, so later records keep
/// their numbers.
struct RecordSplitter {
    record_size: usize,
    partial: Vec<u8>,
    next_frn: u64,
}

impl RecordSplitter {
    fn new(record_size: usize) -> Self {
        Self {
            record_size,
            partial: Vec::with_capacity(record_size),
            next_frn: 0,
        }
    }

    fn feed(&mut self, mut data: &mut [u8], mut visit: impl FnMut(u64, &mut [u8])) {
        if !self.partial.is_empty() {
            let take = (self.record_size - self.partial.len()).min(data.len());
            self.partial.extend_from_slice(&data[..take]);
            data = &mut data[take..];
            if self.partial.len() == self.record_size {
                visit(self.next_frn, &mut self.partial);
                self.next_frn += 1;
                self.partial.clear();
            }
        }
        for record in data.chunks_mut(self.record_size) {
            if record.len() == self.record_size {
                visit(self.next_frn, record);
                self.next_frn += 1;
            } else {
                self.partial.extend_from_slice(record);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RecordSplitter;

    #[test]
    fn records_split_between_runs_keep_their_numbers() {
        let mut records = RecordSplitter::new(4);
        let mut seen = Vec::new();
        for run in [
            vec![0u8, 0, 0, 0, 1, 1],
            vec![1, 1, 2, 2],
            vec![2, 2, 3, 3, 3, 3],
        ] {
            let mut run = run;
            records.feed(&mut run, |frn, record| seen.push((frn, record.to_vec())));
        }
        let expected: Vec<(u64, Vec<u8>)> = (0..4u8).map(|i| (i as u64, vec![i; 4])).collect();
        assert_eq!(seen, expected);
        assert_eq!(records.next_frn, 4);
    }
}
