//! File checksums on demand, one algorithm at a time.
use md5::Digest as _;
use sha2::Digest as _;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const CHUNK: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Algorithm {
    Sha256,
    Sha512,
    Sha384,
    Sha1,
    Md5,
    Crc32,
}

impl Algorithm {
    /// Menu order: the usual choice first.
    pub const ALL: [Self; 6] = [
        Self::Sha256,
        Self::Sha512,
        Self::Sha384,
        Self::Sha1,
        Self::Md5,
        Self::Crc32,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Md5 => "MD5",
            Self::Sha1 => "SHA-1",
            Self::Sha256 => "SHA-256",
            Self::Sha384 => "SHA-384",
            Self::Sha512 => "SHA-512",
            Self::Crc32 => "CRC32",
        }
    }
}

enum Hasher {
    Md5(md5::Md5),
    Sha1(sha1::Sha1),
    Sha256(sha2::Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
    Crc32(crc32fast::Hasher),
}

impl Hasher {
    fn new(algorithm: Algorithm) -> Self {
        match algorithm {
            Algorithm::Md5 => Self::Md5(md5::Md5::new()),
            Algorithm::Sha1 => Self::Sha1(sha1::Sha1::new()),
            Algorithm::Sha256 => Self::Sha256(sha2::Sha256::new()),
            Algorithm::Sha384 => Self::Sha384(sha2::Sha384::new()),
            Algorithm::Sha512 => Self::Sha512(sha2::Sha512::new()),
            Algorithm::Crc32 => Self::Crc32(crc32fast::Hasher::new()),
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Self::Md5(hasher) => hasher.update(data),
            Self::Sha1(hasher) => hasher.update(data),
            Self::Sha256(hasher) => hasher.update(data),
            Self::Sha384(hasher) => hasher.update(data),
            Self::Sha512(hasher) => hasher.update(data),
            Self::Crc32(hasher) => hasher.update(data),
        }
    }

    fn finish(self) -> String {
        match self {
            Self::Md5(hasher) => hex(&hasher.finalize()),
            Self::Sha1(hasher) => hex(&hasher.finalize()),
            Self::Sha256(hasher) => hex(&hasher.finalize()),
            Self::Sha384(hasher) => hex(&hasher.finalize()),
            Self::Sha512(hasher) => hex(&hasher.finalize()),
            Self::Crc32(hasher) => format!("{:08x}", hasher.finalize()),
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

/// Lower-case hex checksum of the file; `Ok(None)` when cancelled.
/// `progress` gets the bytes read so far.
pub fn compute(
    path: &Path,
    algorithm: Algorithm,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> Result<Option<String>, String> {
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    compute_from(&mut file, algorithm, cancel, &mut progress)
}

fn compute_from(
    reader: &mut (impl Read + Send),
    algorithm: Algorithm,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(u64),
) -> Result<Option<String>, String> {
    let mut hasher = Hasher::new(algorithm);
    let mut current = vec![0u8; CHUNK];
    let mut next = vec![0u8; CHUNK];
    let mut length = fill(reader, &mut current)?;
    let mut done = 0u64;
    while length > 0 {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        // Read the next chunk while this one is hashed.
        let (_, read) = rayon::join(
            || hasher.update(&current[..length]),
            || fill(reader, &mut next),
        );
        done += length as u64;
        progress(done);
        std::mem::swap(&mut current, &mut next);
        length = read?;
    }
    Ok(Some(hasher.finish()))
}

/// Reads until the buffer is full or the input ends.
fn fill(reader: &mut impl Read, buffer: &mut [u8]) -> Result<usize, String> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(filled)
}

#[cfg(test)]
#[path = "hashes_tests.rs"]
mod tests;
