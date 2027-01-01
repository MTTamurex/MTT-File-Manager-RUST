use std::io;

use super::{
    check_cancel, limit_exceeded,
    limits::{self, Source, DECODER_KIB},
    File, Job, Selection,
};
use sevenz_rust2::{Archive, BlockDecoder, Error, Password};

mod block;

fn decode_error(error: Error) -> io::Error {
    match error {
        Error::MaxMemLimited { .. }
        | Error::EntryLimitExceeded { .. }
        | Error::TotalSizeLimitExceeded { .. } => limit_exceeded(),
        // The streaming verifier wraps checksum failures in io::Error::other.
        // LZMA2 also reports malformed stream control bytes as InvalidInput.
        Error::Io(error, _)
            if error.get_ref().is_some_and(|cause| cause.is::<Error>())
                || (error.kind() == io::ErrorKind::InvalidInput
                    && error.raw_os_error().is_none()) =>
        {
            io::Error::new(io::ErrorKind::InvalidData, error)
        }
        Error::Io(error, _) | Error::FileOpen(error, _) => error,
        _ => io::Error::new(io::ErrorKind::InvalidData, error),
    }
}

pub(super) fn extract(job: &mut Job<'_>, file: File, selection: &mut Selection) -> io::Result<()> {
    let cancel = job.cancel;
    let mut source = Source {
        inner: file,
        cancel,
        remaining: job.budget.work_left,
    };
    let password = Password::empty();
    // The public metadata reader applies this limit before inflating the
    // header. BlockDecoder inherits it for the data dictionaries as well.
    let archive = Archive::read_with_memory_limit(&mut source, &password, DECODER_KIB)
        .map_err(decode_error)?;
    job.budget.work_left = source.remaining;
    job.budget.scan(archive.files.len())?;
    let mut needed = vec![false; archive.blocks.len()];
    let mut matching = 0;
    for (index, entry) in archive.files.iter().enumerate() {
        check_cancel(cancel)?;
        if entry.is_directory() || selection.relative(entry.name())?.is_none() {
            continue;
        }
        job.budget.check_output(entry.size())?;
        if let Some(block) = archive.stream_map.file_block_index[index] {
            needed[block] = true;
        }
        matching += 1;
    }
    selection.check_matches()?;
    job.set_total(matching)?;

    for (index, needed) in needed.into_iter().enumerate() {
        check_cancel(cancel)?;
        if !needed {
            continue;
        }
        // Charge intermediate streams before constructing any data decoder.
        // Source independently bounds the packed input, including re-reads.
        source.remaining = job.budget.work_left;
        block::check(&archive.blocks[index], job.budget, DECODER_KIB)?;
        let decoder = BlockDecoder::new(1, index, &archive, &password, &mut source);
        decoder
            .for_each_entries(&mut |entry, reader| {
                check_cancel(cancel)?;
                if !entry.is_directory() {
                    if let Some(relative) = selection.relative(entry.name())? {
                        job.copy(&relative, entry.size(), reader)?;
                        return Ok(true);
                    }
                }
                // Keep solid-block alignment and verify skipped data. Explicit
                // draining gives us a cancellation point every 64 KiB.
                limits::copy(reader, &mut io::sink(), cancel)?;
                Ok(true)
            })
            .map_err(decode_error)?;
        job.budget.work_left = job.budget.work_left.min(source.remaining);
    }
    for (index, entry) in archive.files.iter().enumerate() {
        check_cancel(cancel)?;
        if entry.is_directory() {
            if selection.is_all() {
                if let Some(relative) = selection.relative(entry.name())? {
                    job.directory(&relative)?;
                }
            }
        } else if archive.stream_map.file_block_index[index].is_none() {
            if let Some(relative) = selection.relative(entry.name())? {
                job.copy(&relative, entry.size(), &mut io::empty())?;
            }
        }
    }
    Ok(())
}
