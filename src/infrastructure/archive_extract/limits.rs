//! Limits are shared across every archive in one copy/move request.
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) const ENTRY_BYTES: u64 = 16 << 30;
pub(super) const RAR_ENTRY_BYTES: u64 = 1 << 30;
pub(super) const DECODER_KIB: usize = 512 * 1024;
pub(super) const MAX_DIRECTORIES: usize = 256;

pub(super) fn xz_stream() -> io::Result<xz2::stream::Stream> {
    xz2::stream::Stream::new_stream_decoder((DECODER_KIB * 1024) as u64, 0)
        .map_err(io::Error::other)
}

pub(super) fn limit_exceeded() -> io::Error {
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        "Archive extraction limit exceeded",
    )
}

pub(super) fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        // Read::read_exact and many decoders automatically retry Interrupted.
        return Err(io::Error::other("Extraction cancelled"));
    }
    Ok(())
}

/// gzip and LZMA report corrupt input as InvalidInput; Zstd and the 7Z
/// checksum verifier can return Other. Only normalize *decoder reads*.
/// File system failures and errors writing the destination stay distinct.
pub(super) fn decode_error(error: io::Error) -> io::Error {
    if error
        .get_ref()
        .and_then(|e| e.downcast_ref::<xz2::stream::Error>())
        == Some(&xz2::stream::Error::MemLimit)
    {
        return limit_exceeded();
    }
    if error.raw_os_error().is_none()
        && matches!(
            error.kind(),
            io::ErrorKind::InvalidInput | io::ErrorKind::Other
        )
    {
        return io::Error::new(io::ErrorKind::InvalidData, error);
    }
    error
}

pub(super) struct Budget {
    pub(super) scanned_left: usize,
    pub(super) files_left: usize,
    pub(super) directories_left: usize,
    pub(super) bytes_left: u64,
    pub(super) work_left: u64,
    pub(super) zip_metadata_left: u64,
    pub(super) completed: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            scanned_left: 1_000_000,
            files_left: 250_000,
            directories_left: 250_000,
            bytes_left: 64 << 30,
            // Count at least the larger of input and decoded bytes, including
            // skipped data in solid blocks and TAR headers/padding.
            work_left: 128 << 30,
            zip_metadata_left: 128 << 20,
            completed: 0,
        }
    }
}

impl Budget {
    pub(super) fn scan(&mut self, count: usize) -> io::Result<()> {
        self.scanned_left = self
            .scanned_left
            .checked_sub(count)
            .ok_or_else(limit_exceeded)?;
        Ok(())
    }

    pub(super) fn charge_work(&mut self, size: u64) -> io::Result<()> {
        self.work_left = self
            .work_left
            .checked_sub(size)
            .ok_or_else(limit_exceeded)?;
        Ok(())
    }

    pub(super) fn check_output(&self, size: u64) -> io::Result<()> {
        if self.files_left == 0 || size > ENTRY_BYTES || size > self.bytes_left {
            return Err(limit_exceeded());
        }
        Ok(())
    }
}

/// Check cancellation during library-internal scans and reads too.
pub(super) struct Source<'a, R> {
    pub inner: R,
    pub cancel: &'a AtomicBool,
    pub remaining: u64,
}

impl<R: Read> Read for Source<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        check_cancel(self.cancel)?;
        // A metadata reader may request its entire header in one read_exact.
        // Give cancellation a chance between chunks on large/remote inputs.
        // Read-ahead must stay within the current entry. Only a subsequent
        // read at the boundary needs one byte to distinguish EOF from excess.
        let max = self.remaining.max(1).min(buf.len() as u64).min(1 << 20) as usize;
        let n = self.inner.read(&mut buf[..max])?;
        self.remaining = self
            .remaining
            .checked_sub(n as u64)
            .ok_or_else(limit_exceeded)?;
        Ok(n)
    }
}

impl<R: Seek> Seek for Source<'_, R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        check_cancel(self.cancel)?;
        self.inner.seek(pos)
    }
}

/// No decoder may write beyond its pre-authorized size, including one that
/// reports a false size in the archive header or sends data via a callback.
pub(super) struct EntryWriter<'a, W> {
    pub inner: W,
    pub cancel: &'a AtomicBool,
    pub remaining: u64,
}

const COPY_CHUNK: usize = 64 * 1024;

impl<W: Write> EntryWriter<'_, W> {
    pub(super) fn finish(&mut self) -> io::Result<()> {
        if self.remaining != 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.flush()
    }
}

impl<W: Write> Write for EntryWriter<'_, W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        check_cancel(self.cancel)?;
        if data.len() as u64 > self.remaining {
            return Err(limit_exceeded());
        }
        // Native RAR callbacks can exceed the copy loop's chunk size.
        // write_all will recheck cancellation before the next part.
        let written = self.inner.write(&data[..data.len().min(COPY_CHUNK)])?;
        self.remaining -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        check_cancel(self.cancel)?;
        self.inner.flush()
    }
}

pub(super) fn copy(
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    cancel: &AtomicBool,
) -> io::Result<()> {
    let mut buffer = [0u8; COPY_CHUNK];
    loop {
        check_cancel(cancel)?;
        let count = reader.read(&mut buffer).map_err(decode_error)?;
        if count == 0 {
            return Ok(());
        }
        writer.write_all(&buffer[..count])?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_file_work_and_size_budgets_reject_at_the_boundary() {
        let mut budget = Budget {
            scanned_left: 2,
            files_left: 1,
            bytes_left: 3,
            work_left: 4,
            ..Budget::default()
        };
        assert!(budget.scan(2).is_ok());
        assert!(budget.scan(1).is_err());
        assert!(budget.charge_work(4).is_ok());
        assert!(budget.charge_work(1).is_err());
        assert!(budget.check_output(3).is_ok());
        assert!(budget.check_output(4).is_err());
        budget.files_left = 0;
        assert!(budget.check_output(0).is_err());
        assert!(Budget::default().check_output(ENTRY_BYTES + 1).is_err());
    }

    #[test]
    fn limits_are_checked_before_a_write_and_cancellation_stops_the_next_read() {
        let cancel = AtomicBool::new(false);
        let mut output = EntryWriter {
            inner: Vec::new(),
            cancel: &cancel,
            remaining: 3,
        };
        output.write_all(b"ab").unwrap();
        assert!(output.write_all(b"cd").is_err());
        assert_eq!(output.inner, b"ab");
        let mut input = Source {
            inner: io::Cursor::new(b"abc"),
            cancel: &cancel,
            remaining: 1,
        };
        assert_eq!(
            input.read_exact(&mut [0; 3]).unwrap_err().kind(),
            io::ErrorKind::FileTooLarge
        );
        assert_eq!(input.inner.position(), 2);
        cancel.store(true, Ordering::Relaxed);
        assert!(input.read(&mut [0]).is_err());
        assert!(output.write_all(b"c").is_err());
        assert_eq!(input.inner.position(), 2);
        assert_eq!(output.inner, b"ab");
    }

    #[test]
    fn large_callbacks_have_cancellation_points_and_require_complete_output() {
        let cancel = AtomicBool::new(false);
        let mut output = EntryWriter {
            inner: io::sink(),
            cancel: &cancel,
            remaining: COPY_CHUNK as u64 + 1,
        };
        assert_eq!(output.write(&vec![1; COPY_CHUNK + 1]).unwrap(), COPY_CHUNK);
        assert_eq!(
            output.finish().unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        cancel.store(true, Ordering::Relaxed);
        assert!(output.write_all(&[1]).is_err());
        assert_eq!(output.remaining, 1);
        cancel.store(false, Ordering::Relaxed);
        output.write_all(&[1]).unwrap();
        output.finish().unwrap();
    }
}
