//! Writes the index record, then renames the item into the bin.
//!
//! The record is written before the item moves, so a failure or a stopped
//! process can leave an orphan record but never a data entry without one.
//! The record is not flushed to disk before the rename: after a power loss
//! the rename may persist without the record, leaving a data entry that the
//! Recycle Bin does not list.

use super::volume::wide;
use std::ffi::OsString;
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};

/// Shell's own naming: six characters from this alphabet after `$I`/`$R`.
const NAME_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
const NAME_LEN: usize = 6;
const NAME_ATTEMPTS: usize = 4;

pub(super) enum Commit {
    Recycled,
    Cancelled,
    Failed,
}

/// `source` and `bin_dir` are verbatim (`\\?\`) paths on the same volume.
pub(super) fn commit(
    source: &Path,
    bin_dir: &Path,
    record: &[u8],
    is_cancelled: &dyn Fn() -> bool,
) -> Commit {
    let extension = source.extension().map(|extension| {
        let mut suffix = OsString::from(".");
        suffix.push(extension);
        suffix
    });
    for _ in 0..NAME_ATTEMPTS {
        let name = random_name();
        let entry = |prefix: &str| {
            let mut file_name = OsString::from(prefix);
            file_name.push(&name);
            if let Some(extension) = &extension {
                file_name.push(extension);
            }
            bin_dir.join(file_name)
        };
        let (index, content) = (entry("$I"), entry("$R"));
        match write_new(&index, record) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Commit::Failed,
        }
        if is_cancelled() {
            let _ = std::fs::remove_file(&index);
            return Commit::Cancelled;
        }
        // No replace and no copy: a same-volume rename, or nothing at all.
        let moved = unsafe {
            MoveFileExW(
                windows::core::PCWSTR(wide(source).as_ptr()),
                windows::core::PCWSTR(wide(&content).as_ptr()),
                MOVE_FILE_FLAGS(0),
            )
        };
        match moved {
            Ok(()) => return Commit::Recycled,
            Err(error) => {
                let _ = std::fs::remove_file(&index);
                let taken = [ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS]
                    .iter()
                    .any(|code| error.code() == code.to_hresult());
                if !taken {
                    return Commit::Failed;
                }
            }
        }
    }
    Commit::Failed
}

fn write_new(path: &PathBuf, record: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    if let Err(error) = file.write_all(record) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

/// Collisions are resolved by `create_new` and the no-replace rename, so the
/// name needs to be unpredictable enough to rarely collide, not secret.
pub(super) fn random_name() -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    hasher.write_u64(super::index_record::now_filetime());
    let mut bits = hasher.finish();
    (0..NAME_LEN)
        .map(|_| {
            let character = NAME_ALPHABET[(bits % NAME_ALPHABET.len() as u64) as usize];
            bits /= NAME_ALPHABET.len() as u64;
            character as char
        })
        .collect()
}
