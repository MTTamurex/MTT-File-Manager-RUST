//! Places one item in the bin: index file first, item second.
//!
//! If the process stops or a step fails in between, the item is still in
//! its folder and the bin gains at most an unused index file. The index file
//! is not flushed before the rename, so a power loss at that point may keep
//! the rename and lose the index contents: the item then sits in the bin
//! directory without appearing in the Recycle Bin.

use super::volume::wide;
use std::ffi::OsString;
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};

/// Shell names bin entries `$I`/`$R`, six upper-case letters or digits, then
/// the item's extension.
const SUFFIX_LEN: usize = 6;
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
        let name = entry_suffix();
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
        // Flags 0: the call fails if the target exists or is on another volume.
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

/// Uniqueness comes from `create_new` and the no-replace rename; the suffix
/// only has to make a clash unlikely. In practice the standard library gives
/// each `RandomState` different keys (randomly seeded per thread), so even an
/// empty hash differs from call to call; nothing relies on that guarantee.
pub(super) fn entry_suffix() -> String {
    let mut seed = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    let mut suffix = String::with_capacity(SUFFIX_LEN);
    for _ in 0..SUFFIX_LEN {
        let digit = (seed % 36) as u8;
        seed /= 36;
        suffix.push(if digit < 26 {
            char::from(b'A' + digit)
        } else {
            char::from(b'0' + digit - 26)
        });
    }
    suffix
}
