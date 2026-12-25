//! Places one item in the bin: index file first, item second.
//!
//! If the process stops or a step fails in between, the item is still in
//! its folder and the bin gains at most an unused index file. The index file
//! is not flushed before the rename, so a power loss at that point may keep
//! the rename and lose the index contents: the item then sits in the bin
//! directory without appearing in the Recycle Bin.

use crate::infrastructure::windows::relative_file::Directory;
use std::ffi::OsString;
use std::fs::{File, Metadata};
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};

/// Shell names bin entries `$I`/`$R`, six upper-case letters or digits, then
/// the item's extension.
const SUFFIX_LEN: usize = 6;
const NAME_ATTEMPTS: usize = 4;

pub(super) enum Commit {
    Recycled,
    Cancelled,
    Failed,
}

pub(super) fn open_source(path: &Path) -> std::io::Result<(File, Metadata)> {
    let item = File::options()
        .access_mode((DELETE | FILE_READ_ATTRIBUTES).0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .open(path)?;
    let metadata = item.metadata()?;
    Ok((item, metadata))
}

/// Keep both the item and the checked directory open through the rename.
pub(super) fn commit(
    source: &Path,
    item: &File,
    bin: &Directory,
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
            file_name
        };
        let (index, content) = (entry("$I"), entry("$R"));
        let pending = match bin.create(&index) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Commit::Failed,
        };
        if pending.file().write_all(record).is_err() {
            return Commit::Failed;
        }
        if is_cancelled() {
            return Commit::Cancelled;
        }
        match bin.rename(item, &content) {
            Ok(()) => {
                pending.complete();
                return Commit::Recycled;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Commit::Failed,
        }
    }
    Commit::Failed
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
