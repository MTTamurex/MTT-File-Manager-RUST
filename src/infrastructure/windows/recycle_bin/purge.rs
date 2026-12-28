//! Permanent removal of one bin entry without Shell. Remove its index only
//! after the data name is confirmed absent in the pinned directory.
//! Links are removed as links, never followed.
//!
//! A data entry that could not be removed returns its error unchanged:
//! callers hand the entry to Shell, which can ask for elevation and finishes
//! what this left. The index record is removed on a best-effort basis; once
//! the data is gone, a later cleanup retries it.
mod disposition;
mod listing;
mod tree;

use super::entries;
use crate::infrastructure::delete_engine::permanent::{pin_ancestors, FolderPins};
use crate::infrastructure::windows::relative_file;
use disposition::FileRemoval;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Removal {
    /// The data name is absent. Only a record we could not remove may
    /// need the same cleanup as a Shell deletion.
    Gone { index_handled: bool },
    /// The name may be pending deletion or already reused. Recheck it
    /// during final verification, but never request another deletion.
    Unconfirmed,
}

/// Shared by all the direct removal workers for one account directory.
/// Keep the ancestor pins from dispatch through the last removal.
pub(crate) struct PinnedBin {
    _ancestors: FolderPins,
    path: PathBuf,
    directory: std::fs::File,
    file_removal: FileRemoval,
}

impl PinnedBin {
    pub(crate) fn open(bin: &Path) -> io::Result<Self> {
        let mut pins = FolderPins::new();
        pin_ancestors(bin, &mut pins)?;
        let Some((path, Ok(directory))) = pins.remove_entry(bin) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let file_removal = FileRemoval::for_volume(&directory);
        Ok(Self {
            _ancestors: pins,
            path,
            directory,
            file_removal,
        })
    }

    pub(crate) fn remove_entry(
        &self,
        data: &Path,
        cancelled: &(dyn Fn() -> bool + Sync),
        child_removed: &AtomicBool,
    ) -> io::Result<Removal> {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        // Ancestors are pinned for stability; only the bin itself is a target.
        if data.parent() != Some(&self.path) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let bin = &self.directory;
        let index = entries::index_file(data).ok_or(io::ErrorKind::InvalidInput)?;
        let name = data.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let Some(root) = listing::Entry::open_root(bin, name, self.file_removal)? else {
            return Ok(Removal::Unconfirmed);
        };
        // Reserve the record before releasing the data name.
        let record = listing::Entry::open(
            bin,
            index.file_name().ok_or(io::ErrorKind::InvalidInput)?,
            false,
            FileRemoval::OnClose,
        );
        if root.plain_directory() {
            tree::remove_tree(root, cancelled, child_removed)?;
        } else {
            root.remove()?;
        }
        // The disposition can succeed while another reader keeps the name
        // alive. An access error is not evidence of disappearance either.
        let gone = relative_file::inspect_entry(bin, name)
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        if !gone {
            return Ok(Removal::Unconfirmed);
        }
        let index_handled = match record {
            Ok(record) => record.is_directory() || record.remove().is_ok(),
            Err(error) => error.kind() == io::ErrorKind::NotFound,
        };
        Ok(Removal::Gone { index_handled })
    }
}

#[cfg(test)]
pub(crate) fn remove_entry(
    data: &Path,
    cancelled: &(dyn Fn() -> bool + Sync),
    child_removed: &AtomicBool,
) -> io::Result<Removal> {
    PinnedBin::open(data.parent().unwrap())?.remove_entry(data, cancelled, child_removed)
}

/// Whether a per-account bin directory and its `$Recycle.Bin` parent are
/// plain directories. A link in their place would make a removal reach
/// whatever it points to.
pub(crate) fn bin_is_plain(bin: &Path) -> bool {
    let plain = |path: &Path| {
        std::fs::symlink_metadata(path).is_ok_and(|metadata| {
            metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
        })
    };
    plain(bin) && bin.parent().is_some_and(plain)
}

#[cfg(test)]
mod tests {
    use super::{remove_entry, AtomicBool, FileRemoval, PinnedBin, Removal};
    use crate::infrastructure::windows::relative_file::is_delete_pending;
    use std::fs::{self, File};
    use std::io::{Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_SHARE_DELETE;

    #[test]
    fn a_pinned_parent_is_not_another_bin() {
        let dir = tempfile::tempdir().unwrap();
        let child = dir.path().join("bin");
        fs::create_dir(&child).unwrap();
        let bin = PinnedBin::open(&child).unwrap();
        let outside = dir.path().join("$ROTHER.tmp");
        fs::write(&outside, b"keep").unwrap();
        let error = bin
            .remove_entry(&outside, &|| false, &AtomicBool::default())
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(fs::read(outside).unwrap(), b"keep");
    }

    #[test]
    fn a_directory_link_at_the_root_is_removed_without_entering_it() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        fs::create_dir(&target).unwrap();
        let kept = target.join("file.tmp");
        fs::write(&kept, b"keep").unwrap();
        let link = dir.path().join("$RLINK");
        crate::infrastructure::windows::relative_file::test_junction(&link, &target).unwrap();
        remove_entry(&link, &|| false, &AtomicBool::default()).unwrap();
        assert!(!link.try_exists().unwrap());
        assert_eq!(fs::read(kept).unwrap(), b"keep");
    }

    #[test]
    fn deleting_a_file_does_not_require_sharing_read_access() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("$RSHARED.tmp");
        fs::write(&file, b"original").unwrap();
        let mut reader = File::options()
            .read(true)
            .share_mode(FILE_SHARE_DELETE.0)
            .open(&file)
            .unwrap();
        remove_entry(&file, &|| false, &AtomicBool::default()).unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"original");
        drop(reader);
        assert!(!file.try_exists().unwrap());
    }

    #[test]
    fn shared_reader_keeps_the_data_but_the_bin_can_reuse_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("$RSHARED.tmp");
        let index = dir.path().join("$ISHARED.tmp");
        fs::write(&file, b"original").unwrap();
        fs::write(&index, b"index").unwrap();
        let mut reader = File::open(&file).unwrap();
        let bin = PinnedBin::open(dir.path()).unwrap();
        assert_eq!(bin.file_removal, FileRemoval::for_volume(&reader));
        if bin.file_removal == FileRemoval::OnClose {
            return;
        }

        let result = bin
            .remove_entry(&file, &|| false, &AtomicBool::default())
            .unwrap();
        assert_eq!(
            result,
            Removal::Gone {
                index_handled: true
            }
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        File::create_new(&file).unwrap().write_all(b"new").unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"original");
        drop(reader);
        assert_eq!(fs::read(file).unwrap(), b"new");
    }

    #[test]
    fn shared_read_only_file_in_a_tree_keeps_its_other_hard_link() {
        let dir = tempfile::tempdir().unwrap();
        let bin = PinnedBin::open(dir.path()).unwrap();
        if bin.file_removal == FileRemoval::OnClose {
            return;
        }
        let folder = dir.path().join("$RFOLDER");
        fs::create_dir(&folder).unwrap();
        let file = folder.join("child.tmp");
        let other = dir.path().join("other.tmp");
        fs::write(&file, b"original").unwrap();
        fs::hard_link(&file, &other).unwrap();
        let writable = fs::metadata(&file).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        fs::set_permissions(&file, read_only).unwrap();
        let _reader = File::open(&file).unwrap();
        let removed = AtomicBool::default();
        bin.remove_entry(&folder, &|| false, &removed).unwrap();
        assert!(removed.load(std::sync::atomic::Ordering::Relaxed));
        assert!(!folder.try_exists().unwrap());
        assert!(fs::metadata(&other).unwrap().permissions().readonly());
        fs::set_permissions(&other, writable).unwrap();
        assert_eq!(fs::read(other).unwrap(), b"original");
    }

    #[test]
    fn on_close_fallback_keeps_the_index_while_the_data_is_pending() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("$RSHARED.tmp");
        let index = dir.path().join("$ISHARED.tmp");
        fs::write(&file, b"data").unwrap();
        fs::write(&index, b"index").unwrap();
        let reader = File::open(&file).unwrap();
        let mut bin = PinnedBin::open(dir.path()).unwrap();
        bin.file_removal = FileRemoval::OnClose;
        // Both the first request and a later operation must leave a pending entry alone.
        for _ in 0..2 {
            let result = bin
                .remove_entry(&file, &|| false, &AtomicBool::default())
                .unwrap();
            assert_eq!(result, Removal::Unconfirmed);
            assert!(is_delete_pending(&file));
            assert_eq!(fs::read(&index).unwrap(), b"index");
        }
        drop(reader);
        assert!(!file.try_exists().unwrap());
    }

    #[test]
    fn files_and_folders_go_before_their_index_records() {
        let bin = tempfile::tempdir().unwrap();
        let file = bin.path().join("$RFILE.txt");
        std::fs::write(&file, b"data").unwrap();
        std::fs::write(bin.path().join("$IFILE.txt"), b"index").unwrap();
        let folder = bin.path().join("$RFOLDER");
        std::fs::create_dir_all(folder.join("nested")).unwrap();
        std::fs::write(folder.join("nested").join("file.txt"), b"data").unwrap();
        std::fs::write(bin.path().join("$IFOLDER"), b"index").unwrap();
        let unrelated = bin.path().join("$IOTHER");
        std::fs::write(&unrelated, b"index").unwrap();

        let child_removed = AtomicBool::default();
        remove_entry(&file, &|| false, &child_removed).unwrap();
        assert!(!child_removed.load(std::sync::atomic::Ordering::Relaxed));
        remove_entry(&folder, &|| false, &child_removed).unwrap();
        assert!(child_removed.load(std::sync::atomic::Ordering::Relaxed));
        let left: Vec<_> = std::fs::read_dir(bin.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, ["$IOTHER"]);
    }

    #[test]
    fn an_entry_without_index_record_is_removed_and_a_missing_entry_fails() {
        let bin = tempfile::tempdir().unwrap();
        let file = bin.path().join("$RLONE.txt");
        std::fs::write(&file, b"data").unwrap();
        remove_entry(&file, &|| false, &AtomicBool::default()).unwrap();
        assert!(!file.exists());
        let error = remove_entry(&file, &|| false, &AtomicBool::default()).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn read_only_files_and_folders_are_removed() {
        let bin = tempfile::tempdir().unwrap();
        let folder = bin.path().join("$RLOCKED");
        std::fs::create_dir(&folder).unwrap();
        let inner = folder.join("file.txt");
        std::fs::write(&inner, b"data").unwrap();
        let file = bin.path().join("$RLOCKED.txt");
        std::fs::write(&file, b"data").unwrap();
        for path in [&inner, &file] {
            let mut permissions = std::fs::metadata(path).unwrap().permissions();
            permissions.set_readonly(true);
            std::fs::set_permissions(path, permissions).unwrap();
        }
        remove_entry(&folder, &|| false, &AtomicBool::default()).unwrap();
        remove_entry(&file, &|| false, &AtomicBool::default()).unwrap();
        assert!(!folder.exists() && !file.exists());
    }

    #[test]
    fn only_plain_bin_directories_and_parents_qualify() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin").join("account");
        std::fs::create_dir_all(&bin).unwrap();
        assert!(super::bin_is_plain(&bin));
        assert!(!super::bin_is_plain(&root.path().join("missing")));
        let file = root.path().join("bin").join("file");
        std::fs::write(&file, b"x").unwrap();
        assert!(!super::bin_is_plain(&file));
    }

    #[test]
    fn a_failed_removal_keeps_the_index_record() {
        let bin = tempfile::tempdir().unwrap();
        let file = bin.path().join("$RBUSY.txt");
        let index = bin.path().join("$IBUSY.txt");
        std::fs::write(&file, b"data").unwrap();
        std::fs::write(&index, b"index").unwrap();
        // An open handle without delete sharing makes the removal fail.
        let _busy = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1) // FILE_SHARE_READ only
            .open(&file)
            .unwrap();
        assert!(remove_entry(&file, &|| false, &AtomicBool::default()).is_err());
        assert!(file.exists() && index.exists());
    }
}
