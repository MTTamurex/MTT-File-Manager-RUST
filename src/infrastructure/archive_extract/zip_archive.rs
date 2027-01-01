use super::{
    check_cancel, limit_exceeded,
    limits::{Source, DECODER_KIB},
    File, Job, Selection,
};
use std::io::{self, Read, Seek, SeekFrom, Write};
use zip::{read::ZipFileEntry, unstable::read::ZipIterable, CompressionMethod, HasZipMetadata};

mod layout;

fn zip_error(error: zip::result::ZipError) -> io::Error {
    match error {
        zip::result::ZipError::Io(error) => error,
        _ => io::Error::new(io::ErrorKind::InvalidData, error),
    }
}

pub(super) fn extract(job: &mut Job<'_>, file: File, selection: &mut Selection) -> io::Result<()> {
    // Cover the EOCD scan, central directory, local headers and any gaps.
    let remaining = job.budget.zip_metadata_left;
    let source = Source {
        inner: layout::DirectoryWindow::new(file, remaining)?,
        cancel: job.cancel,
        remaining,
    };
    let mut archive = ZipIterable::try_new(source, Default::default())
        .map_err(zip_error)?
        .enforce_header_consistency(true);
    job.budget.scan(archive.len())?;

    // ZipIterable checks each header pair. Check the whole layout as well,
    // before publishing the first selected entry.
    let files = archive.files().map_err(zip_error)?;
    files.reader_mut().inner.allow_local_headers();
    let mut layout = layout::Layout::default();
    let mut selected = Vec::new();
    let mut matching = 0;
    let mut directories = 0;
    for entry in files.by_ref() {
        check_cancel(job.cancel)?;
        let entry = entry.map_err(zip_error)?;
        layout.record(&entry)?;
        if entry.is_dir() && !selection.is_all() {
            continue;
        }
        if let Some(relative) = selection.relative(&entry.name().map_err(zip_error)?)? {
            if entry.is_dir() {
                directories += 1;
            } else {
                matching += 1;
            }
            if matching > job.budget.files_left || directories > job.budget.directories_left {
                return Err(limit_exceeded());
            }
            selected.push((relative, entry));
        }
    }
    let source = files.reader_mut();
    layout.validate(source)?;
    job.budget.zip_metadata_left = source.remaining;
    selection.check_matches()?;
    job.set_total(matching)?;
    // The codec requests small chunks. Buffer packed bytes once per archive,
    // under the same per-entry bound as the ZIP reader's inner Take.
    let mut content = io::BufReader::with_capacity(128 * 1024, source);
    for (relative, data) in selected {
        check_cancel(job.cancel)?;
        if data.is_dir() {
            job.directory(&relative)?;
            continue;
        }
        let size = data.size();
        job.budget.check_output(size)?;
        job.budget.charge_work(size.max(data.compressed_size()))?;
        if data.encrypted() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        content.get_mut().remaining = data.compressed_size();
        match data.compression() {
            CompressionMethod::Lzma => {
                let mut properties = [0u8; 9];
                compressed_body(content.get_mut(), &data)?.read_exact(&mut properties)?;
                // with_reader seeks back to the start of the checked stream.
                content.get_mut().remaining = data.compressed_size();
                if u16::from_le_bytes([properties[2], properties[3]]) != 5 {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let dictionary = u32::from_le_bytes(properties[5..9].try_into().unwrap());
                if dictionary as usize > DECODER_KIB * 1024 {
                    return Err(limit_exceeded());
                }
                let memory = lzma_rust2::lzma_get_memory_usage_by_props(dictionary, properties[4])
                    .map_err(|_| io::ErrorKind::InvalidData)?;
                if memory as usize > DECODER_KIB {
                    return Err(limit_exceeded());
                }
            }
            CompressionMethod::Xz => {
                // The ZIP library does not expose XZ's dictionary limit.
                let stream = super::limits::xz_stream()?;
                let body = compressed_body(&mut content, &data)?;
                let mut decoder = xz2::read::XzDecoder::new_stream(body, stream);
                let cancel = job.cancel;
                job.write(&relative, size, |out| {
                    copy_with_crc(&mut decoder, out, cancel, data.crc32())
                })?;
                continue;
            }
            // ZIP PPMd encodes at most 256 MiB. The pinned zstd streaming
            // decoder has a 128 MiB default window, below our 512 MiB limit.
            _ => {}
        }
        let mut entry = data
            .with_reader(&mut content, zip::ZipReadOptions::new())
            .map_err(zip_error)?;
        job.copy(&relative, size, &mut entry)?;
    }
    Ok(())
}

/// Reuse the offset computed by the library during local header validation.
fn compressed_body<'a, R: Read + Seek>(
    source: &'a mut R,
    data: &ZipFileEntry<'_>,
) -> io::Result<io::Take<&'a mut R>> {
    let start = data
        .get_metadata()
        .data_start
        .get()
        .ok_or(io::ErrorKind::InvalidData)?;
    source.seek(SeekFrom::Start(*start))?;
    Ok(source.take(data.compressed_size()))
}

fn copy_with_crc(
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    cancel: &std::sync::atomic::AtomicBool,
    expected: u32,
) -> io::Result<()> {
    let mut crc = crc32fast::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        let n = reader.read(&mut buf).map_err(super::limits::decode_error)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        crc.update(&buf[..n]);
    }
    if crc.finalize() != expected {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}
