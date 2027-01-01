use std::cell::Cell;
use std::io::{self, Read};

use super::{
    check_cancel,
    limits::{self, Source, DECODER_KIB},
    File, Job, Selection,
};

// tar reads GNU long names, PAX records and sparse maps before returning a
// member. Limit that whole phase independently from the entry payload.
const HEADER_BYTES: u64 = 8 << 20;

struct HeaderBudget<'a, R> {
    inner: R,
    available: &'a Cell<u64>,
}

impl<R: Read> Read for HeaderBudget<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.available.get();
        let max = remaining.saturating_add(1).min(buf.len() as u64) as usize;
        let count = self
            .inner
            .read(&mut buf[..max])
            .map_err(limits::decode_error)?;
        self.available.set(
            remaining
                .checked_sub(count as u64)
                .ok_or_else(super::limit_exceeded)?,
        );
        Ok(count)
    }
}

pub(super) fn extract(
    job: &mut Job<'_>,
    file: File,
    ext: &str,
    selection: &mut Selection,
) -> io::Result<()> {
    let mut input = Source {
        inner: file,
        cancel: job.cancel,
        remaining: job.budget.work_left,
    };
    let decoder: Box<dyn Read + '_> = match ext {
        "tar.gz" => Box::new(flate2::bufread::GzDecoder::new(
            io::BufReader::with_capacity(128 * 1024, &mut input),
        )),
        "tar.bz2" => Box::new(bzip2::read::BzDecoder::new(&mut input)),
        "tar.xz" => {
            let stream = super::limits::xz_stream()?;
            Box::new(xz2::read::XzDecoder::new_stream(&mut input, stream))
        }
        "tar.zst" => {
            let mut decoder = zstd::stream::read::Decoder::new(&mut input)?;
            decoder.window_log_max((DECODER_KIB * 1024).ilog2())?;
            Box::new(decoder)
        }
        "tar" => Box::new(&mut input),
        _ => return Err(io::ErrorKind::Unsupported.into()),
    };
    // Count every decoded byte, including the data tar skips to reach a
    // selected entry. Give the remainder to the next archive in this request.
    let mut decoded = Source {
        inner: decoder,
        cancel: job.cancel,
        remaining: job.budget.work_left,
    };
    let available = Cell::new(HEADER_BYTES);
    let mut archive = tar::Archive::new(HeaderBudget {
        inner: &mut decoded,
        available: &available,
    });
    for result in archive.entries()? {
        check_cancel(job.cancel)?;
        job.budget.scan(1)?;
        let mut entry = result.map_err(limits::decode_error)?;
        let kind = entry.header().entry_type();
        // Global PAX records describe the archive, not a filesystem item.
        if selection.is_all() && kind.is_pax_global_extensions() {
            available.set(HEADER_BYTES);
            continue;
        }
        if kind.is_dir() {
            if selection.is_all() {
                if let Some(relative) = selection.relative(&entry.path()?.to_string_lossy())? {
                    job.directory(&relative)?;
                }
            }
        } else {
            // Never publish a link or special member as a successful empty file.
            if selection.is_all()
                && !kind.is_file()
                && !kind.is_gnu_sparse()
                && !kind.is_contiguous()
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if let Some(relative) = selection.relative(&entry.path()?.to_string_lossy())? {
                available.set(u64::MAX);
                job.copy(&relative, entry.size(), &mut entry)?;
                available.set(HEADER_BYTES);
                continue;
            }
        }
        // The next iterator call also skips the current member's stored data.
        // Sparse holes do not take up space in the input stream.
        let stored = if entry.header().entry_type().is_gnu_sparse() {
            entry.header().entry_size()?
        } else {
            entry.size()
        };
        available.set(HEADER_BYTES.saturating_add(stored));
    }
    // tar stops at the first zero header. Read through the compression
    // trailer so a truncated stream or invalid checksum cannot look complete.
    if ext != "tar" {
        limits::copy(&mut decoded, &mut io::sink(), job.cancel)?;
    }
    job.budget.work_left = decoded.remaining;
    drop(decoded);
    job.budget.work_left = job.budget.work_left.min(input.remaining);
    selection.check_matches()
}
