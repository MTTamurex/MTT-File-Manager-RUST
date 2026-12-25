//! Whole-archive checks from ZipArchive::validate_header_consistency that
//! ZipIterable does not perform. Retain only names and occupied byte ranges.
use std::collections::HashSet;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use zip::read::ZipFileEntry;
use zip::unstable::format::{blocks::ZipLocalEntryBlock, magic::Magic};
use zip::HasZipMetadata;

/// The ZIP64 end record can include an extensible data sector. zip 9.10.1
/// checks that the record ends at the locator, then allocates its full length
/// *before* read_exact. Bound that span during directory discovery as well as
/// counting reads. File data and local headers can be anywhere in the archive.
pub(super) struct DirectoryWindow {
    file: std::fs::File,
    earliest: u64,
}

impl DirectoryWindow {
    pub(super) fn new(file: std::fs::File, limit: u64) -> io::Result<Self> {
        let earliest = file.metadata()?.len().saturating_sub(limit);
        Ok(Self { file, earliest })
    }

    pub(super) fn allow_local_headers(&mut self) {
        self.earliest = 0;
    }
}

impl Read for DirectoryWindow {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.file.read(buffer)
    }
}

impl Seek for DirectoryWindow {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let offset = self.file.seek(pos)?;
        if offset < self.earliest {
            return Err(super::limit_exceeded());
        }
        Ok(offset)
    }
}

#[derive(Default)]
pub(super) struct Layout {
    names: HashSet<Box<[u8]>>,
    ranges: Vec<Range<u64>>,
    directory: Option<u64>,
}

impl Layout {
    pub(super) fn record(&mut self, entry: &ZipFileEntry<'_>) -> io::Result<()> {
        let directory = *self.directory.get_or_insert(entry.central_header_start());
        let end = entry
            .get_metadata()
            .data_start
            .get()
            .and_then(|offset| offset.checked_add(entry.compressed_size()))
            .ok_or(io::ErrorKind::InvalidData)?;
        if end > directory || !self.names.insert(entry.name_raw().into()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.ranges.push(entry.header_start()..end);
        Ok(())
    }

    pub(super) fn validate(mut self, reader: &mut (impl Read + Seek)) -> io::Result<()> {
        drop(self.names);
        self.ranges.sort_unstable_by_key(|range| range.start);
        let mut end = 0;
        for range in self.ranges {
            if range.start < end {
                return Err(io::ErrorKind::InvalidData.into());
            }
            check_gap(reader, end, range.start)?;
            end = range.end;
        }
        check_gap(reader, end, self.directory.unwrap_or(0))
    }
}

const SIGNATURE: [u8; 4] = Magic::LOCAL_FILE_HEADER_SIGNATURE.to_le_bytes();
const FIXED: usize = SIGNATURE.len() + size_of::<ZipLocalEntryBlock>();

fn check_gap(reader: &mut (impl Read + Seek), mut start: u64, end: u64) -> io::Result<()> {
    // Data descriptors and alignment padding shorter than a local header
    // need no extra I/O. Longer gaps can contain an unlisted local entry.
    if end - start < FIXED as u64 {
        return Ok(());
    }
    let mut buffer = vec![0; (end - start).min(64 * 1024) as usize];
    while end - start >= FIXED as u64 {
        let len = (end - start).min(buffer.len() as u64) as usize;
        reader.seek(SeekFrom::Start(start))?;
        reader.read_exact(&mut buffer[..len])?;
        for (offset, mut bytes) in buffer[..len].windows(FIXED).enumerate() {
            if !bytes.starts_with(&SIGNATURE) {
                continue;
            }
            if let Ok(header) = ZipLocalEntryBlock::parse(&mut bytes) {
                let fields =
                    u64::from(header.file_name_length) + u64::from(header.extra_field_length);
                if fields <= end - start - (offset + FIXED) as u64 {
                    return Err(io::ErrorKind::InvalidData.into());
                }
            }
        }
        // Retain possible headers spanning two chunks.
        start += (len - FIXED + 1) as u64;
    }
    Ok(())
}
