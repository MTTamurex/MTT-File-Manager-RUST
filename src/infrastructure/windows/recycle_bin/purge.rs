//! Permanent removal of one bin entry without Shell: its data entry first,
//! its index record only once the data is gone, so a failure never leaves
//! data the bin no longer lists. Links are removed as links, never followed.
//!
//! A data entry that could not be removed returns its error unchanged:
//! callers hand the entry to Shell, which can ask for elevation and finishes
//! what this left. The index record is removed on a best-effort basis; once
//! the data is gone, a later cleanup retries it.
use super::entries;
use crate::infrastructure::delete_engine::permanent::{pin_ancestors, FolderPins};
use std::io;

mod listing;
mod tree;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

/// Shared by all the direct removal workers for one account directory.
/// Keep the ancestor pins from dispatch through the last removal.
pub(crate) struct PinnedBin(FolderPins);

impl PinnedBin {
    pub(crate) fn open(bin: &Path) -> io::Result<Self> {
        let mut pins = FolderPins::new();
        pin_ancestors(bin, &mut pins)?;
        Ok(Self(pins))
    }

    pub(crate) fn remove_entry(
        &self,
        data: &Path,
        cancelled: &(dyn Fn() -> bool + Sync),
        child_removed: &AtomicBool,
    ) -> io::Result<()> {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let bin = data
            .parent()
            .and_then(|parent| self.0.get(parent))
            .and_then(|pin| pin.as_ref().ok())
            .ok_or(io::ErrorKind::InvalidInput)?;
        let index = entries::index_file(data).ok_or(io::ErrorKind::InvalidInput)?;
        let root = listing::Entry::open(
            bin,
            data.file_name().ok_or(io::ErrorKind::InvalidInput)?,
            true,
        )?;
        // Reserve the corresponding record before starting. If it is absent or
        // busy, never retry its name: another record could take its place.
        let record = index
            .file_name()
            .and_then(|name| listing::Entry::open(bin, name, false).ok());
        if root.plain_directory() {
            tree::remove_tree(root, cancelled, child_removed)?;
        } else {
            root.remove()?;
        }
        if let Some(record) = record.filter(|entry| !entry.is_directory()) {
            let _ = record.remove();
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn remove_entry(
    data: &Path,
    cancelled: &(dyn Fn() -> bool + Sync),
    child_removed: &AtomicBool,
) -> io::Result<()> {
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
    use super::{remove_entry, AtomicBool};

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
        use std::os::windows::fs::OpenOptionsExt;
        let _busy = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1) // FILE_SHARE_READ only
            .open(&file)
            .unwrap();
        assert!(remove_entry(&file, &|| false, &AtomicBool::default()).is_err());
        assert!(file.exists() && index.exists());
    }
}
