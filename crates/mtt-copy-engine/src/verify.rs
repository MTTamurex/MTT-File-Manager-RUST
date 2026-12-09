//! Optional check that a finished copy holds exactly its source's bytes,
//! before the copy is published. The copy is opened with the file cache
//! bypassed, so the check reads back what reached the disk.
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/// Bytes compared per step.
const STEP: usize = 1024 * 1024;
/// Uncached reads must start at, and ask for, multiples of the sector size;
/// 4 KiB is a multiple of every sector size drives use.
const SECTOR: usize = 4096;

/// One sector of memory at a sector-aligned address.
#[derive(Clone, Copy)]
#[repr(C, align(4096))]
struct Sector([u8; SECTOR]);

/// A run of sectors, usable as one aligned byte buffer.
struct SectorBuffer(Vec<Sector>);

impl SectorBuffer {
    fn new(bytes: usize) -> Self {
        Self(vec![Sector([0; SECTOR]); bytes.div_ceil(SECTOR)])
    }

    fn bytes(&mut self) -> &mut [u8] {
        let length = self.0.len() * SECTOR;
        // SAFETY: `Sector` is plain bytes with no padding (`repr(C)`, size =
        // alignment = SECTOR), so the vector is `length` initialised bytes.
        unsafe { std::slice::from_raw_parts_mut(self.0.as_mut_ptr().cast::<u8>(), length) }
    }
}

#[cfg(windows)]
fn open_bypassing_cache(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_FLAG_NO_BUFFERING;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_NO_BUFFERING.0)
        .open(path)
}

#[cfg(not(windows))]
fn open_bypassing_cache(path: &Path) -> io::Result<File> {
    File::open(path)
}

fn mismatch() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Copy verification failed: the copy differs from the source",
    )
}

/// Reads up to `wanted` bytes of the copy into `buffer`, asking for whole
/// sectors. Returns how many arrived; fewer than `wanted` means the copy ended.
fn read_sectors(copy: &mut File, buffer: &mut [u8], wanted: usize) -> io::Result<usize> {
    let request = wanted.next_multiple_of(SECTOR).min(buffer.len());
    let mut arrived = 0;
    while arrived < wanted {
        let read = match copy.read(&mut buffer[arrived..request]) {
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        arrived += read;
        // Only the end of the file gives a partial sector, and nothing can be
        // read on from an unaligned position.
        if read == 0 || read % SECTOR != 0 {
            break;
        }
    }
    Ok(arrived)
}

/// Compares the main data stream of `copy` with `source`, step by step over
/// the source's length. `checkpoint` runs before each step, so pausing and
/// cancelling keep working during a long check; `compared` hears how many
/// bytes each matching step covered.
pub(crate) fn same_contents(
    source: &Path,
    copy: &Path,
    checkpoint: impl Fn() -> io::Result<()>,
    mut compared: impl FnMut(u64),
) -> io::Result<()> {
    let mut original = File::open(source)?;
    let mut copied = open_bypassing_cache(copy)?;
    let length = original.metadata()?.len();
    if copied.metadata()?.len() != length {
        return Err(mismatch());
    }
    let mut expected = vec![0u8; STEP];
    let mut actual = SectorBuffer::new(STEP);
    let mut remaining = length;
    while remaining > 0 {
        checkpoint()?;
        let wanted = usize::try_from(remaining).map_or(STEP, |left| left.min(STEP));
        // A source that ends early no longer matches its copy.
        original
            .read_exact(&mut expected[..wanted])
            .map_err(|error| match error.kind() {
                io::ErrorKind::UnexpectedEof => mismatch(),
                _ => error,
            })?;
        let arrived = read_sectors(&mut copied, actual.bytes(), wanted)?;
        if arrived < wanted || expected[..wanted] != actual.bytes()[..wanted] {
            return Err(mismatch());
        }
        remaining -= wanted as u64;
        compared(wanted as u64);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{same_contents, SECTOR, STEP};
    use std::io::ErrorKind;

    /// Writes both files and checks the copy against the source.
    fn check(source: &[u8], copy: &[u8]) -> std::io::Result<()> {
        let folder = tempfile::tempdir().unwrap();
        let (source_path, copy_path) = (folder.path().join("a.bin"), folder.path().join("b.bin"));
        std::fs::write(&source_path, source).unwrap();
        std::fs::write(&copy_path, copy).unwrap();
        same_contents(&source_path, &copy_path, || Ok(()), |_| {})
    }

    fn pattern(length: usize) -> Vec<u8> {
        (0..length)
            .map(|index| (index % 253) as u8 ^ 0x5a)
            .collect()
    }

    #[test]
    fn equal_files_pass_whatever_their_length() {
        for length in [0, 1, SECTOR - 1, SECTOR, SECTOR + 1, STEP, 2 * STEP + 7] {
            let bytes = pattern(length);
            assert!(check(&bytes, &bytes).is_ok(), "{length} bytes");
        }
    }

    #[test]
    fn a_single_flipped_bit_in_a_later_step_is_found() {
        let source = pattern(STEP + 3 * SECTOR + 9);
        let mut copy = source.clone();
        copy[STEP + SECTOR] ^= 0x10;
        assert_eq!(
            check(&source, &copy).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }

    #[test]
    fn copies_of_another_length_fail() {
        let source = pattern(3 * SECTOR);
        assert!(check(&source, &source[1..]).is_err());
        assert!(check(&source, &[source.as_slice(), &[1]].concat()).is_err());
        assert!(check(b"", b"x").is_err());
        assert!(check(b"x", b"").is_err());
    }

    #[test]
    fn a_failing_checkpoint_ends_the_check_with_its_error() {
        let bytes = pattern(SECTOR);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("same.bin");
        std::fs::write(&path, &bytes).unwrap();
        let stopped = same_contents(&path, &path, || Err(ErrorKind::Interrupted.into()), |_| {});
        assert_eq!(stopped.unwrap_err().kind(), ErrorKind::Interrupted);
    }
}
