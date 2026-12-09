//! Optional byte-for-byte check of a finished copy before it is published.
//! The copy is read without the file cache, so the bytes compared are the
//! ones on disk, not the ones Windows still holds in memory after writing.
use std::alloc::{alloc, dealloc, Layout};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

const CHUNK: usize = 1024 * 1024;
/// Unbuffered reads need sector-aligned buffers; 4 KiB covers every sector size in use.
const ALIGNMENT: usize = 4096;

/// A heap buffer whose address and length suit unbuffered reads.
struct AlignedBuffer {
    pointer: *mut u8,
    layout: Layout,
}

impl AlignedBuffer {
    fn new(size: usize) -> io::Result<Self> {
        let layout = Layout::from_size_align(size, ALIGNMENT)
            .map_err(|_| io::Error::other("Invalid verification buffer"))?;
        // SAFETY: the layout has a nonzero size.
        let pointer = unsafe { alloc(layout) };
        if pointer.is_null() {
            return Err(io::Error::from(io::ErrorKind::OutOfMemory));
        }
        Ok(Self { pointer, layout })
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: `pointer` owns `layout.size()` bytes for the buffer's lifetime.
        unsafe { std::slice::from_raw_parts_mut(self.pointer, self.layout.size()) }
    }
}

impl Drop for AlignedBuffer {
    fn drop(&mut self) {
        // SAFETY: allocated with this layout in `new`.
        unsafe { dealloc(self.pointer, self.layout) };
    }
}

#[cfg(windows)]
fn open_uncached(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_NO_BUFFERING)
        .open(path)
}

#[cfg(not(windows))]
fn open_uncached(path: &Path) -> io::Result<File> {
    File::open(path)
}

/// Reads until `buffer` is full or the input ends.
fn fill(file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// Like `fill`, for a file opened without the cache: a short read means the
/// end of the file, and reading on from that unaligned offset would fail.
fn fill_uncached(file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => {
                filled += read;
                if read % ALIGNMENT != 0 {
                    break;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

fn differs() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Copy verification failed: the copy differs from the source",
    )
}

/// Compares the main data stream of `copy` with `source`. `checkpoint` runs
/// between chunks so pause and cancellation keep working on large files.
pub(crate) fn same_contents(
    source: &Path,
    copy: &Path,
    checkpoint: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let mut original = File::open(source)?;
    let mut copied = open_uncached(copy)?;
    let mut expected = vec![0u8; CHUNK];
    let mut actual = AlignedBuffer::new(CHUNK)?;
    loop {
        checkpoint()?;
        // Unbuffered reads ask for whole aligned chunks; the last one comes back short.
        let read = fill_uncached(&mut copied, actual.as_mut_slice())?;
        let wanted = fill(&mut original, &mut expected[..read.clamp(1, CHUNK)])?;
        if read == 0 {
            return if wanted == 0 { Ok(()) } else { Err(differs()) };
        }
        if wanted != read || expected[..read] != actual.as_mut_slice()[..read] {
            return Err(differs());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::same_contents;

    fn pair(source: &[u8], copy: &[u8]) -> (tempfile::TempDir, std::io::Result<()>) {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("source.bin"), dir.path().join("copy.bin"));
        std::fs::write(&a, source).unwrap();
        std::fs::write(&b, copy).unwrap();
        let result = same_contents(&a, &b, || Ok(()));
        (dir, result)
    }

    fn data(length: usize) -> Vec<u8> {
        (0..length).map(|index| (index * 31 % 251) as u8).collect()
    }

    #[test]
    fn identical_files_pass_at_every_size() {
        for length in [0, 1, 4095, 4096, 4097, super::CHUNK, super::CHUNK * 2 + 3] {
            let bytes = data(length);
            assert!(pair(&bytes, &bytes).1.is_ok(), "length {length}");
        }
    }

    #[test]
    fn one_changed_byte_fails() {
        let source = data(super::CHUNK + 10);
        let mut copy = source.clone();
        copy[super::CHUNK + 5] ^= 1;
        let error = pair(&source, &copy).1.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn shorter_or_longer_copies_fail() {
        let source = data(5000);
        assert!(pair(&source, &source[..4999]).1.is_err());
        let mut longer = source.clone();
        longer.push(0);
        assert!(pair(&source, &longer).1.is_err());
        assert!(pair(&[], &[1]).1.is_err());
        assert!(pair(&[1], &[]).1.is_err());
    }

    #[test]
    fn cancellation_stops_the_check() {
        let bytes = data(10);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.bin");
        std::fs::write(&path, &bytes).unwrap();
        let cancelled = same_contents(&path, &path, || {
            Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
        });
        assert_eq!(
            cancelled.unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );
    }
}
